use arboard::Clipboard;
use crossterm::{
    cursor,
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
        MouseButton, MouseEventKind,
    },
    queue,
    style::{Attribute, Color, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor},
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use std::env;
use std::ffi::{CStr, CString};
use std::fs;
use std::io::{stdout, BufWriter, IoSlice, Read, Result, Write};
use std::os::raw::{c_char, c_int};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use syntect::easy::HighlightLines;
use syntect::highlighting::{Style as SynStyle, ThemeSet};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

extern "C" {
    fn vibe_format_status(
        buf: *mut c_char,
        buf_size: usize,
        line: usize,
        col: usize,
        modified: c_int,
        lang: *const c_char,
        err_count: usize,
        warn_count: usize,
        mode_tag: *const c_char,
    );
    fn vibe_classify_line(line: *const c_char, lang: *const c_char) -> c_int;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiagKind {
    None = 0,
    Warn = 1,
    Err = 2,
}

impl DiagKind {
    fn from_c(v: c_int) -> Self {
        match v {
            1 => DiagKind::Warn,
            2 => DiagKind::Err,
            _ => DiagKind::None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LangKind {
    Python,
    Java,
    Rust,
    C,
    Text,
}

impl LangKind {
    fn from_label(label: &str) -> Option<Self> {
        match label.trim().to_lowercase().as_str() {
            "python" | "py" => Some(LangKind::Python),
            "java" => Some(LangKind::Java),
            "rust" | "rs" => Some(LangKind::Rust),
            "c" | "h" => Some(LangKind::C),
            "text" | "txt" => Some(LangKind::Text),
            _ => None,
        }
    }

    fn detect_by_ext(path: Option<&str>) -> Option<Self> {
        let p = path?;
        let lower = p.to_lowercase();
        if lower.ends_with(".py") {
            Some(LangKind::Python)
        } else if lower.ends_with(".java") {
            Some(LangKind::Java)
        } else if lower.ends_with(".rs") {
            Some(LangKind::Rust)
        } else if lower.ends_with(".c") || lower.ends_with(".h") {
            Some(LangKind::C)
        } else {
            None
        }
    }

    fn detect_by_structure_and_libs(lines: &[String], ps: &SyntaxSet) -> Option<Self> {
        let sample = lines.join("\n");
        let mut py_score: i32 = 0;
        let mut java_score: i32 = 0;
        let mut rust_score: i32 = 0;
        let mut c_score: i32 = 0;

        if let Some(syn) = ps.find_syntax_by_first_line(lines.first().map(|s| s.as_str()).unwrap_or("")) {
            match syn.name.to_lowercase().as_str() {
                s if s.contains("python") => py_score += 20,
                s if s.contains("java") => java_score += 20,
                s if s.contains("rust") => rust_score += 20,
                s if s.contains("c") => c_score += 20,
                _ => {}
            }
        }

        for line in lines {
            let t = line.trim();
            if t.is_empty() {
                continue;
            }
            if t.starts_with("def ") || t.starts_with("async def ") || t.starts_with("from ") || t.starts_with("import ") {
                py_score += 12;
            }
            if t.starts_with('@') || t.contains("self.") || t.contains("elif ") || t.contains("print(") {
                py_score += 8;
            }
            if t.starts_with("public class ") || t.starts_with("package ") || t.starts_with("import java.") {
                java_score += 16;
            }
            if t.contains("System.out.") || t.contains("String[] args") || t.contains("public static void main") {
                java_score += 18;
            }
            if t.starts_with("fn ") || t.starts_with("pub fn ") || t.starts_with("use ") || t.starts_with("impl ") || t.starts_with("mod ") {
                rust_score += 15;
            }
            if t.contains("println!(") || t.contains("let mut ") || t.contains("::") || t.contains("->") || t.contains("match ") {
                rust_score += 10;
            }
            if t.starts_with("#include") || t.starts_with("#define") || t.starts_with("typedef ") {
                c_score += 16;
            }
            if t.contains("printf(") || t.contains("malloc(") || t.contains("int main(") || t.contains("->") {
                c_score += 12;
            }
        }

        if let Some(detected) = Self::run_external_helper("python3", "scripts/vibe_detect.py", &sample)
            .or_else(|| Self::run_external_helper("python", "scripts/vibe_detect.py", &sample))
        {
            match detected {
                LangKind::Python => py_score += 10,
                LangKind::Java => java_score += 10,
                LangKind::Rust => rust_score += 10,
                LangKind::C => c_score += 10,
                LangKind::Text => {}
            }
        }

        if let Some(detected) = Self::run_java_helper(&sample) {
            match detected {
                LangKind::Python => py_score += 10,
                LangKind::Java => java_score += 10,
                LangKind::Rust => rust_score += 10,
                LangKind::C => c_score += 10,
                LangKind::Text => {}
            }
        }

        let best = [
            (py_score, LangKind::Python),
            (java_score, LangKind::Java),
            (rust_score, LangKind::Rust),
            (c_score, LangKind::C),
        ]
        .into_iter()
        .max_by_key(|(sc, _)| *sc);

        match best {
            Some((sc, lang)) if sc > 0 => Some(lang),
            _ => None,
        }
    }

    fn run_external_helper(bin: &str, script: &str, sample: &str) -> Option<LangKind> {
        if !Path::new(script).exists() {
            return None;
        }
        let mut child = Command::new(bin)
            .arg(script)
            .arg("")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(sample.as_bytes());
        }
        let out = child.wait_with_output().ok()?;
        if !out.status.success() {
            return None;
        }
        Self::from_label(&String::from_utf8_lossy(&out.stdout))
    }

    fn run_java_helper(sample: &str) -> Option<LangKind> {
        let class_dir = Path::new("scripts");
        if !class_dir.join("VibeDetect.class").exists() {
            return None;
        }
        let mut child = Command::new("java")
            .arg("-cp")
            .arg("scripts")
            .arg("VibeDetect")
            .arg("")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(sample.as_bytes());
        }
        let out = child.wait_with_output().ok()?;
        if !out.status.success() {
            return None;
        }
        Self::from_label(&String::from_utf8_lossy(&out.stdout))
    }

    fn detect_universal(path: Option<&str>, lines: &[String], ps: &SyntaxSet) -> Self {
        if let Some(ext_lang) = Self::detect_by_ext(path) {
            return ext_lang;
        }
        if let Some(struct_lang) = Self::detect_by_structure_and_libs(lines, ps) {
            return struct_lang;
        }
        LangKind::Text
    }

    fn c_name(self) -> &'static str {
        match self {
            LangKind::Python => "python",
            LangKind::Java => "java",
            LangKind::Rust => "rust",
            LangKind::C => "c",
            LangKind::Text => "text",
        }
    }

    fn syntax_token(self) -> &'static str {
        match self {
            LangKind::Python => "py",
            LangKind::Java => "java",
            LangKind::Rust => "rs",
            LangKind::C => "c",
            LangKind::Text => "txt",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UiMode {
    Edit,
    Search,
    Tree,
    ConfirmSwitch,
    PkgPrompt,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Pos {
    line: usize,
    col: usize,
}

impl Ord for Pos {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.line, self.col).cmp(&(other.line, other.col))
    }
}

impl PartialOrd for Pos {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

struct StyledChar {
    ch: char,
    fg: Color,
    is_comment: bool,
}

struct TreeEntry {
    label: String,
    path: PathBuf,
    is_dir: bool,
    is_current: bool,
}

#[derive(Default)]
#[allow(dead_code)]
struct Layout {
    cols: usize,
    rows: usize,
    header_rows: usize,
    view_rows: usize,
    tree_width: usize,
    editor_start_x: usize,
    gutter_width: usize,
    code_cols: usize,
    tree_top: usize,
}

#[derive(Clone, Debug)]
struct VibeTheme {
    bg: Color,
    fg: Color,
    comment_fg: Color,
    comment_bg: Color,
    gutter_fg: Color,
    header_bg: Color,
    header_fg: Color,
    tree_dir_ansi: String,
    tree_file_ansi: String,
    help_title_ansi: String,
    help_cmd_ansi: String,
}

impl Default for VibeTheme {
    fn default() -> Self {
        Self {
            bg: Color::Reset,
            fg: Color::White,
            comment_fg: Color::Rgb { r: 192, g: 192, b: 192 },
            comment_bg: Color::Reset,
            gutter_fg: Color::Rgb { r: 120, g: 120, b: 120 },
            header_bg: Color::Rgb { r: 28, g: 28, b: 32 },
            header_fg: Color::Rgb { r: 255, g: 0, b: 69 },
            tree_dir_ansi: String::from("\x1b[1;38;5;197m"),
            tree_file_ansi: String::from("\x1b[38;5;252m"),
            help_title_ansi: String::from("\x1b[1;38;5;197m"),
            help_cmd_ansi: String::from("\x1b[38;5;220m"),
        }
    }
}

fn parse_hex_color(raw: &str) -> Option<Color> {
    let s = raw.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(Color::Rgb { r, g, b })
}

fn hex_to_ansi_fg(raw: &str) -> Option<String> {
    if let Some(Color::Rgb { r, g, b }) = parse_hex_color(raw) {
        Some(format!("\x1b[38;2;{};{};{}m", r, g, b))
    } else {
        None
    }
}

fn json_extract_str(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{}\"", key);
    let pos = json.find(&needle)?;
    let after_key = &json[pos + needle.len()..];
    let colon = after_key.find(':')?;
    let val_start = after_key[colon + 1..].trim_start();
    if !val_start.starts_with('"') {
        return None;
    }
    let inner = &val_start[1..];
    let end = inner.find('"')?;
    Some(inner[..end].to_string())
}

fn vibeconf_save_path() -> PathBuf {
    if let Ok(home) = env::var("USERPROFILE").or_else(|_| env::var("HOME")) {
        PathBuf::from(home).join(".vibeconf")
    } else {
        PathBuf::from(".vibeconf")
    }
}

fn load_vibe_theme() -> VibeTheme {
    let mut theme = VibeTheme::default();
    let p = vibeconf_save_path();
    let local_p = PathBuf::from(".vibeconf");
    let content = fs::read_to_string(&local_p)
        .or_else(|_| fs::read_to_string(&p))
        .ok();
    if let Some(json) = content {
        if let Some(v) = json_extract_str(&json, "background").and_then(|s| parse_hex_color(&s)) {
            theme.bg = v;
        }
        if let Some(v) = json_extract_str(&json, "foreground").and_then(|s| parse_hex_color(&s)) {
            theme.fg = v;
        }
        if let Some(v) = json_extract_str(&json, "comment_fg").and_then(|s| parse_hex_color(&s)) {
            theme.comment_fg = v;
        }
        if let Some(v) = json_extract_str(&json, "comment_bg").and_then(|s| parse_hex_color(&s)) {
            theme.comment_bg = v;
        }
        if let Some(v) = json_extract_str(&json, "gutter_fg").and_then(|s| parse_hex_color(&s)) {
            theme.gutter_fg = v;
        }
        if let Some(v) = json_extract_str(&json, "header_bg").and_then(|s| parse_hex_color(&s)) {
            theme.header_bg = v;
        }
        if let Some(v) = json_extract_str(&json, "header_fg").and_then(|s| parse_hex_color(&s)) {
            theme.header_fg = v;
        }
        if let Some(v) = json_extract_str(&json, "tree_dir").and_then(|s| hex_to_ansi_fg(&s)) {
            theme.tree_dir_ansi = v;
        }
        if let Some(v) = json_extract_str(&json, "tree_file").and_then(|s| hex_to_ansi_fg(&s)) {
            theme.tree_file_ansi = v;
        }
        if let Some(v) = json_extract_str(&json, "help_title").and_then(|s| hex_to_ansi_fg(&s)) {
            theme.help_title_ansi = v;
        }
        if let Some(v) = json_extract_str(&json, "help_cmd").and_then(|s| hex_to_ansi_fg(&s)) {
            theme.help_cmd_ansi = v;
        }
    }
    theme
}

fn github_to_raw_url(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.contains("github.com") && trimmed.contains("/blob/") {
        return trimmed
            .replace("https://github.com/", "https://raw.githubusercontent.com/")
            .replace("/blob/", "/");
    }
    trimmed.to_string()
}

fn run_conf_load(source: Option<&str>) -> Result<()> {
    let Some(raw_src) = source else {
        println!("\x1b[1;38;5;197mVIBE 1b1v - Theme Config\x1b[0m");
        println!("  Usage: \x1b[38;5;220mvibe conf load <file.vibeconf | github_url>\x1b[0m");
        println!("  Active path: {}", vibeconf_save_path().display());
        return Ok(());
    };

    let json_text = if raw_src.starts_with("http://") || raw_src.starts_with("https://") {
        let url = github_to_raw_url(raw_src);
        let output = Command::new("curl")
            .args(["-fsSL", &url])
            .output()?;
        if !output.status.success() {
            eprintln!("conf load error: failed to download ({})", url);
            return Ok(());
        }
        String::from_utf8_lossy(&output.stdout).to_string()
    } else {
        match fs::read_to_string(raw_src) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("conf load error: {} ({})", raw_src, e);
                return Ok(());
            }
        }
    };

    if !json_text.trim_start().starts_with('{') {
        eprintln!("conf load error: not a valid .vibeconf JSON file.");
        return Ok(());
    }

    let dest = vibeconf_save_path();
    fs::write(&dest, &json_text)?;
    println!("\x1b[32mTheme loaded:\x1b[0m {} -> {}", raw_src, dest.display());
    Ok(())
}

fn run_conf_show() -> Result<()> {
    let p = vibeconf_save_path();
    let local_p = PathBuf::from(".vibeconf");
    let chosen = if local_p.exists() {
        Some(local_p)
    } else if p.exists() {
        Some(p)
    } else {
        None
    };

    if let Some(path) = chosen {
        let content = fs::read_to_string(&path).unwrap_or_default();
        println!("\x1b[1;38;5;197mVIBE 1b1v - Active Theme Config\x1b[0m");
        println!("  \x1b[36mPath:\x1b[0m {}", path.display());
        println!("{}", content);
    } else {
        println!("\x1b[33mNo .vibeconf found. Using built-in VIBE default theme.\x1b[0m");
        println!("  Expected path: {}", vibeconf_save_path().display());
    }
    Ok(())
}

fn run_conf_reset() -> Result<()> {
    let p = vibeconf_save_path();
    if p.exists() {
        fs::remove_file(&p)?;
        println!("\x1b[32mTheme reset:\x1b[0m removed {}", p.display());
    } else {
        println!("\x1b[33mAlready using built-in VIBE default theme.\x1b[0m");
    }
    Ok(())
}

fn run_conf_init() -> Result<()> {
    let sample = r##"{
  "name": "vibe-default",
  "background": "#0d0d10",
  "foreground": "#f0f0f4",
  "comment_fg": "#c0c0c0",
  "comment_bg": "#18181d",
  "gutter_fg": "#7a7a85",
  "header_bg": "#1c1c20",
  "header_fg": "#ff0045",
  "tree_dir": "#ff0045",
  "tree_file": "#e4e4ec",
  "help_title": "#ff0045",
  "help_cmd": "#f5c242"
}
"##;
    let p = PathBuf::from(".vibeconf");
    fs::write(&p, sample)?;
    println!("\x1b[32mCreated:\x1b[0m {}", p.display());
    Ok(())
}

struct Editor {
    lines: Vec<String>,
    cursor: Pos,
    anchor: Option<Pos>,
    row_offset: usize,
    col_offset: usize,
    filename: Option<String>,
    lang: LangKind,
    modified: bool,
    message: String,
    clipboard: Option<Clipboard>,
    undo_stack: Vec<(Vec<String>, Pos)>,
    mode: UiMode,
    search_query: String,
    pkg_query: String,
    tree_entries: Vec<TreeEntry>,
    tree_selected: usize,
    tree_visible: bool,
    pending_open: Option<PathBuf>,
    last_saved_notice: bool,
    ps: SyntaxSet,
    ts: ThemeSet,
    layout: Layout,
    theme: VibeTheme,
}

impl Editor {
    fn new(filename: Option<String>) -> Self {
        let ps = SyntaxSet::load_defaults_newlines();
        let ts = ThemeSet::load_defaults();
        let mut lines = vec![String::new()];
        let mut message = String::from("Tab:Pane ^S:Save ^X:Quit ^R:Run ^B:Build ^D:Debug ^K:Pkg ^H:Help");

        if let Some(ref name) = filename {
            if let Ok(mut file) = fs::File::open(name) {
                let mut content = String::new();
                let _ = file.read_to_string(&mut content);
                lines = content.lines().map(|s| s.to_string()).collect();
                if content.ends_with('\n') || lines.is_empty() {
                    lines.push(String::new());
                }
            } else {
                message = format!("New file: {}", name);
            }
        }

        let lang = LangKind::detect_universal(filename.as_deref(), &lines, &ps);
        let mut ed = Self {
            lines,
            cursor: Pos { line: 0, col: 0 },
            anchor: None,
            row_offset: 0,
            col_offset: 0,
            filename,
            lang,
            modified: false,
            message,
            clipboard: Clipboard::new().ok(),
            undo_stack: Vec::new(),
            mode: UiMode::Edit,
            search_query: String::new(),
            pkg_query: String::new(),
            tree_entries: Vec::new(),
            tree_selected: 0,
            tree_visible: true,
            pending_open: None,
            last_saved_notice: false,
            ps,
            ts,
            layout: Layout::default(),
            theme: load_vibe_theme(),
        };
        ed.refresh_tree();
        ed
    }

    fn tree_root(&self) -> PathBuf {
        if let Some(ref fname) = self.filename {
            let p = Path::new(fname);
            if let Some(parent) = p.parent() {
                if !parent.as_os_str().is_empty() {
                    return parent.to_path_buf();
                }
            }
        }
        env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }

    fn current_file_canonical(&self) -> Option<PathBuf> {
        self.filename.as_deref().map(|f| {
            fs::canonicalize(f).unwrap_or_else(|_| PathBuf::from(f))
        })
    }

    fn walk_tree(
        dir: &Path,
        prefix: &str,
        depth: usize,
        current_canon: Option<&Path>,
        out: &mut Vec<TreeEntry>,
        selected_idx: &mut Option<usize>,
    ) {
        if depth > 3 {
            return;
        }
        let Ok(read_dir) = fs::read_dir(dir) else {
            return;
        };
        let mut items: Vec<_> = read_dir.filter_map(|e| e.ok()).collect();
        items.sort_by_key(|e| {
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            (!is_dir, e.file_name().to_string_lossy().to_lowercase())
        });

        let count = items.len();
        for (idx, entry) in items.into_iter().enumerate() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name == "target" || name == ".git" {
                continue;
            }
            let is_last = idx + 1 == count;
            let branch = if is_last { "`-- " } else { "|-- " };
            let child_prefix = if is_last { "    " } else { "|   " };
            let path = entry.path();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let entry_canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            let is_current = !is_dir
                && current_canon
                    .map(|c| c == entry_canon.as_path())
                    .unwrap_or(false);
            let marker = if is_current { " <-- HERE" } else { "" };
            let suffix = if is_dir { "/" } else { "" };
            let entry_pos = out.len();
            if is_current && selected_idx.is_none() {
                *selected_idx = Some(entry_pos);
            }
            out.push(TreeEntry {
                label: format!("{}{}{}{}{}", prefix, branch, name, suffix, marker),
                path: path.clone(),
                is_dir,
                is_current,
            });
            if is_dir {
                Self::walk_tree(
                    &path,
                    &format!("{}{}", prefix, child_prefix),
                    depth + 1,
                    current_canon,
                    out,
                    selected_idx,
                );
            }
        }
    }

    fn refresh_tree(&mut self) {
        let root = self.tree_root();
        let current_canon = self.current_file_canonical();
        let mut entries = Vec::new();
        entries.push(TreeEntry {
            label: format!("[{}]", root.display()),
            path: root.clone(),
            is_dir: true,
            is_current: false,
        });
        let mut found_idx: Option<usize> = None;
        Self::walk_tree(
            &root,
            "",
            0,
            current_canon.as_deref(),
            &mut entries,
            &mut found_idx,
        );
        self.tree_entries = entries;
        if let Some(idx) = found_idx {
            self.tree_selected = idx;
        } else if self.tree_selected >= self.tree_entries.len() {
            self.tree_selected = 0;
        }
    }

    fn load_file_path(&mut self, path: &Path) {
        let path_str = path.to_string_lossy().to_string();
        if let Ok(mut file) = fs::File::open(path) {
            let mut content = String::new();
            let _ = file.read_to_string(&mut content);
            self.lines = content.lines().map(|s| s.to_string()).collect();
            if content.ends_with('\n') || self.lines.is_empty() {
                self.lines.push(String::new());
            }
            self.cursor = Pos { line: 0, col: 0 };
            self.anchor = None;
            self.row_offset = 0;
            self.col_offset = 0;
            self.filename = Some(path_str.clone());
            self.lang = LangKind::detect_universal(Some(&path_str), &self.lines, &self.ps);
            self.modified = false;
            self.last_saved_notice = false;
            self.undo_stack.clear();
            self.pending_open = None;
            self.mode = UiMode::Edit;
            self.refresh_tree();
            self.message = format!("Opened: {}", path_str);
        } else {
            self.message = format!("Cannot open: {}", path_str);
        }
    }

    fn request_open_tree_selection(&mut self) {
        let Some(entry) = self.tree_entries.get(self.tree_selected) else {
            return;
        };
        if entry.is_dir {
            return;
        }
        let target = entry.path.clone();
        if self.modified || self.last_saved_notice {
            self.pending_open = Some(target);
            self.mode = UiMode::ConfirmSwitch;
            if self.modified {
                self.message = String::from("WARNING: Unsaved changes! (Y: Switch, N: Cancel, S: Save & Switch)");
            } else {
                self.message = String::from("NOTICE: Current file was just saved. Switch file? (Y/Enter: Yes, N/Esc: Stay)");
            }
            return;
        }
        self.load_file_path(&target);
    }

    fn toggle_tree_visible(&mut self) {
        self.tree_visible = !self.tree_visible;
        if self.tree_visible {
            self.refresh_tree();
            self.message = String::from("Tree opened (Tab: Focus, Ctrl+T: Hide)");
        } else {
            if self.mode == UiMode::Tree {
                self.mode = UiMode::Edit;
            }
            self.message = String::from("Tree closed (Ctrl+T: Show)");
        }
    }

    fn toggle_tab_focus(&mut self) {
        if !self.tree_visible {
            self.tree_visible = true;
            self.refresh_tree();
            self.mode = UiMode::Tree;
            self.message = String::from("Tree opened & active (Enter: Open, Tab: Editor, Ctrl+T: Hide)");
            return;
        }
        if self.mode == UiMode::Edit {
            self.refresh_tree();
            self.mode = UiMode::Tree;
            if self.last_saved_notice {
                self.message = String::from("NOTICE: File is saved. Tree active (Enter: Open, Tab: Editor)");
            } else if self.modified {
                self.message = String::from("WARNING: Current file has unsaved changes. Tree active (Enter: Open, Tab: Editor)");
            } else {
                self.message = String::from("Tree active (Up/Down: Move, Enter: Open, Tab: Back to Editor)");
            }
        } else if self.mode == UiMode::Tree {
            self.mode = UiMode::Edit;
            self.message = String::from("Editor active (Tab: Switch to Tree)");
        }
    }

    fn line_diag(&self, line: &str) -> DiagKind {
        let c_line = CString::new(line.replace('\0', " ")).unwrap_or_default();
        let c_lang = CString::new(self.lang.c_name()).unwrap_or_default();
        unsafe { DiagKind::from_c(vibe_classify_line(c_line.as_ptr(), c_lang.as_ptr())) }
    }

    fn count_diags(&self) -> (usize, usize) {
        let mut errs = 0usize;
        let mut warns = 0usize;
        for l in &self.lines {
            match self.line_diag(l) {
                DiagKind::Err => errs += 1,
                DiagKind::Warn => warns += 1,
                DiagKind::None => {}
            }
        }
        (errs, warns)
    }

    fn save_undo(&mut self) {
        if self.undo_stack.len() > 100 {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push((self.lines.clone(), self.cursor));
    }

    fn undo(&mut self) {
        if let Some((lines, cursor)) = self.undo_stack.pop() {
            self.lines = lines;
            self.cursor = cursor;
            self.anchor = None;
            self.modified = true;
            self.last_saved_notice = false;
            self.message = String::from("Undo");
        }
    }

    fn line_len_chars(&self, line: usize) -> usize {
        self.lines[line].chars().count()
    }

    fn char_to_byte(s: &str, char_idx: usize) -> usize {
        s.char_indices().nth(char_idx).map(|(i, _)| i).unwrap_or(s.len())
    }

    fn selection_range(&self) -> Option<(Pos, Pos)> {
        self.anchor.map(|a| {
            if a <= self.cursor {
                (a, self.cursor)
            } else {
                (self.cursor, a)
            }
        })
    }

    fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection_range()?;
        if start == end {
            return None;
        }
        if start.line == end.line {
            let line = &self.lines[start.line];
            let s = Self::char_to_byte(line, start.col);
            let e = Self::char_to_byte(line, end.col);
            return Some(line[s..e].to_string());
        }
        let mut out = String::new();
        let first = &self.lines[start.line];
        out.push_str(&first[Self::char_to_byte(first, start.col)..]);
        out.push('\n');
        for l in (start.line + 1)..end.line {
            out.push_str(&self.lines[l]);
            out.push('\n');
        }
        let last = &self.lines[end.line];
        out.push_str(&last[..Self::char_to_byte(last, end.col)]);
        Some(out)
    }

    fn delete_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection_range() else {
            return false;
        };
        if start == end {
            self.anchor = None;
            return false;
        }
        self.save_undo();
        if start.line == end.line {
            let line = &mut self.lines[start.line];
            let s = Self::char_to_byte(line, start.col);
            let e = Self::char_to_byte(line, end.col);
            line.replace_range(s..e, "");
        } else {
            let tail = {
                let last = &self.lines[end.line];
                last[Self::char_to_byte(last, end.col)..].to_string()
            };
            let first = &mut self.lines[start.line];
            first.truncate(Self::char_to_byte(first, start.col));
            first.push_str(&tail);
            self.lines.drain((start.line + 1)..=end.line);
        }
        self.cursor = start;
        self.anchor = None;
        self.modified = true;
        self.last_saved_notice = false;
        true
    }

    fn insert_str(&mut self, text: &str) {
        self.delete_selection();
        self.save_undo();
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        for ch in normalized.chars() {
            if ch == '\n' {
                let line = &mut self.lines[self.cursor.line];
                let idx = Self::char_to_byte(line, self.cursor.col);
                let rest = line.split_off(idx);
                self.lines.insert(self.cursor.line + 1, rest);
                self.cursor.line += 1;
                self.cursor.col = 0;
            } else {
                let line = &mut self.lines[self.cursor.line];
                let idx = Self::char_to_byte(line, self.cursor.col);
                line.insert(idx, ch);
                self.cursor.col += 1;
            }
        }
        self.modified = true;
        self.last_saved_notice = false;
    }

    fn backspace(&mut self) {
        if self.delete_selection() {
            return;
        }
        if self.cursor.col > 0 {
            self.save_undo();
            let line = &mut self.lines[self.cursor.line];
            let end = Self::char_to_byte(line, self.cursor.col);
            let start = Self::char_to_byte(line, self.cursor.col - 1);
            line.replace_range(start..end, "");
            self.cursor.col -= 1;
            self.modified = true;
            self.last_saved_notice = false;
        } else if self.cursor.line > 0 {
            self.save_undo();
            let curr = self.lines.remove(self.cursor.line);
            self.cursor.line -= 1;
            self.cursor.col = self.line_len_chars(self.cursor.line);
            self.lines[self.cursor.line].push_str(&curr);
            self.modified = true;
            self.last_saved_notice = false;
        }
    }

    fn delete_char(&mut self) {
        if self.delete_selection() {
            return;
        }
        let len = self.line_len_chars(self.cursor.line);
        if self.cursor.col < len {
            self.save_undo();
            let line = &mut self.lines[self.cursor.line];
            let start = Self::char_to_byte(line, self.cursor.col);
            let end = Self::char_to_byte(line, self.cursor.col + 1);
            line.replace_range(start..end, "");
            self.modified = true;
            self.last_saved_notice = false;
        } else if self.cursor.line + 1 < self.lines.len() {
            self.save_undo();
            let next = self.lines.remove(self.cursor.line + 1);
            self.lines[self.cursor.line].push_str(&next);
            self.modified = true;
            self.last_saved_notice = false;
        }
    }

    fn launch_separate_window(cmd: &str) -> std::io::Result<()> {
        #[cfg(target_os = "windows")]
        {
            Command::new("cmd")
                .args(["/C", "start", "VIBE 1b1v", "cmd", "/K", cmd])
                .spawn()
                .map(|_| ())
        }
        #[cfg(target_os = "macos")]
        {
            let escaped = cmd.replace('\\', "\\\\").replace('"', "\\\"");
            Command::new("osascript")
                .args(["-e", &format!("tell application \"Terminal\" to do script \"{}\"", escaped)])
                .spawn()
                .map(|_| ())
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            let shell_cmd = format!("{}; echo ''; echo 'Press Enter to close...'; read _", cmd);
            Command::new("x-terminal-emulator")
                .args(["-e", "sh", "-c", &shell_cmd])
                .spawn()
                .or_else(|_| {
                    Command::new("gnome-terminal")
                        .args(["--", "sh", "-c", &shell_cmd])
                        .spawn()
                })
                .or_else(|_| {
                    Command::new("konsole")
                        .args(["-e", "sh", "-c", &shell_cmd])
                        .spawn()
                })
                .or_else(|_| {
                    Command::new("xterm")
                        .args(["-e", "sh", "-c", &shell_cmd])
                        .spawn()
                })
                .map(|_| ())
        }
    }

    fn run_in_window_or_fallback(&mut self, cmd: &str, label: &str) {
        match Self::launch_separate_window(cmd) {
            Ok(()) => {
                self.message = format!("Opened separate window for {}: {}", label, cmd);
            }
            Err(_) => match Self::run_shell_cmd(cmd) {
                Ok(out) => {
                    let text = if out.status.success() {
                        String::from_utf8_lossy(&out.stdout).trim().to_string()
                    } else {
                        let se = String::from_utf8_lossy(&out.stderr).trim().to_string();
                        if se.is_empty() {
                            String::from_utf8_lossy(&out.stdout).trim().to_string()
                        } else {
                            se
                        }
                    };
                    let summary: String = text.lines().next().unwrap_or("Done").chars().take(80).collect();
                    self.message = if out.status.success() {
                        format!("{} OK: {}", label, summary)
                    } else {
                        format!("{} ERR: {}", label, summary)
                    };
                }
                Err(e) => {
                    self.message = format!("{} failed: {}", label, e);
                }
            },
        }
    }

    fn debug_current_file(&mut self) {
        self.save();
        let Some(ref fname) = self.filename else {
            self.message = String::from("No file to debug");
            return;
        };
        let cmd = match self.lang {
            LangKind::Python => format!("python3 -m pdb \"{}\" || python -m pdb \"{}\"", fname, fname),
            LangKind::Rust => {
                #[cfg(target_os = "windows")]
                {
                    format!("rustc -g \"{}\" -o .vibe_dbg.exe && (where rust-gdb >nul 2>nul && rust-gdb .vibe_dbg.exe || .vibe_dbg.exe)", fname)
                }
                #[cfg(not(target_os = "windows"))]
                {
                    format!("rustc -g \"{}\" -o .vibe_dbg && (command -v rust-gdb >/dev/null 2>&1 && rust-gdb ./.vibe_dbg || (command -v gdb >/dev/null 2>&1 && gdb ./.vibe_dbg || ./.vibe_dbg))", fname)
                }
            }
            LangKind::C => {
                #[cfg(target_os = "windows")]
                {
                    format!("gcc -g \"{}\" -o .vibe_dbg.exe && (where gdb >nul 2>nul && gdb .vibe_dbg.exe || .vibe_dbg.exe)", fname)
                }
                #[cfg(not(target_os = "windows"))]
                {
                    format!("gcc -g \"{}\" -o .vibe_dbg && (command -v gdb >/dev/null 2>&1 && gdb ./.vibe_dbg || (command -v lldb >/dev/null 2>&1 && lldb ./.vibe_dbg || ./.vibe_dbg))", fname)
                }
            }
            LangKind::Java => format!("jdb \"{}\" || java -agentlib:jdwp=transport=dt_socket,server=y,suspend=y,address=*:5005 \"{}\"", fname, fname),
            LangKind::Text => {
                self.message = String::from("Cannot debug plain text file");
                return;
            }
        };
        self.run_in_window_or_fallback(&cmd, "Debug");
    }

    fn run_shell_cmd(cmd: &str) -> std::io::Result<std::process::Output> {
        #[cfg(target_os = "windows")]
        {
            Command::new("cmd").args(["/C", cmd]).output()
        }
        #[cfg(not(target_os = "windows"))]
        {
            Command::new("sh").args(["-c", cmd]).output()
        }
    }

    fn run_current_file(&mut self) {
        self.save();
        let Some(ref fname) = self.filename else {
            self.message = String::from("No file to run");
            return;
        };
        let cmd = match self.lang {
            LangKind::Python => format!("python3 \"{}\" || python \"{}\"", fname, fname),
            LangKind::Rust => {
                #[cfg(target_os = "windows")]
                {
                    format!("rustc \"{}\" -o .vibe_tmp_bin.exe && .vibe_tmp_bin.exe", fname)
                }
                #[cfg(not(target_os = "windows"))]
                {
                    format!("rustc \"{}\" -o .vibe_tmp_bin && ./.vibe_tmp_bin", fname)
                }
            }
            LangKind::C => {
                #[cfg(target_os = "windows")]
                {
                    format!("gcc \"{}\" -o .vibe_tmp_bin.exe && .vibe_tmp_bin.exe", fname)
                }
                #[cfg(not(target_os = "windows"))]
                {
                    format!("gcc \"{}\" -o .vibe_tmp_bin && ./.vibe_tmp_bin", fname)
                }
            }
            LangKind::Java => format!("java \"{}\"", fname),
            LangKind::Text => {
                self.message = String::from("Cannot run plain text file");
                return;
            }
        };
        self.run_in_window_or_fallback(&cmd, "Run");
    }

    fn build_current_file(&mut self) {
        self.save();
        let Some(ref fname) = self.filename else {
            self.message = String::from("No file to build");
            return;
        };
        let cmd = match self.lang {
            LangKind::Python => format!("python3 -m py_compile \"{}\" || python -m py_compile \"{}\"", fname, fname),
            LangKind::Rust => {
                if Path::new("Cargo.toml").exists() {
                    String::from("cargo build")
                } else {
                    format!("rustc \"{}\"", fname)
                }
            }
            LangKind::C => {
                #[cfg(target_os = "windows")]
                let out_bin = "a.exe";
                #[cfg(not(target_os = "windows"))]
                let out_bin = "a.out";
                format!("gcc \"{}\" -o {}", fname, out_bin)
            }
            LangKind::Java => format!("javac \"{}\"", fname),
            LangKind::Text => {
                self.message = String::from("Nothing to build for plain text");
                return;
            }
        };
        self.run_in_window_or_fallback(&cmd, "Build");
    }

    fn install_package(&mut self) {
        let pkg = self.pkg_query.trim().to_string();
        if pkg.is_empty() {
            self.message = String::from("Package name empty");
            return;
        }
        let output = match self.lang {
            LangKind::Python => Command::new("python3")
                .args(["-m", "pip", "install", &pkg])
                .output()
                .or_else(|_| Command::new("pip").args(["install", &pkg]).output()),
            LangKind::Rust => Command::new("cargo").args(["add", &pkg]).output(),
            LangKind::Java => {
                self.message = format!("Add '{}' to pom.xml / build.gradle", pkg);
                return;
            }
            LangKind::C => {
                self.message = format!("Link with -l{} when compiling C", pkg);
                return;
            }
            LangKind::Text => {
                Command::new("python3")
                    .args(["-m", "pip", "install", &pkg])
                    .output()
                    .or_else(|_| Command::new("pip").args(["install", &pkg]).output())
            }
        };
        match output {
            Ok(out) => {
                if out.status.success() {
                    self.message = format!("Installed package: {}", pkg);
                } else {
                    let err = String::from_utf8_lossy(&out.stderr);
                    let first: String = err.lines().next().unwrap_or("Install error").chars().take(80).collect();
                    self.message = format!("Pkg ERR: {}", first);
                }
            }
            Err(e) => {
                self.message = format!("Pkg failed: {}", e);
            }
        }
    }

    fn save(&mut self) {
        if self.filename.is_none() {
            self.filename = Some(String::from("untitled.txt"));
        }
        let name = self.filename.clone().unwrap();
        self.lang = LangKind::detect_universal(Some(&name), &self.lines, &self.ps);
        let data = self.lines.join("\n");
        let write_res = fs::File::create(&name).and_then(|mut f| {
            let slices = [IoSlice::new(data.as_bytes())];
            f.write_vectored(&slices)
        });
        match write_res {
            Ok(_) => {
                self.modified = false;
                self.last_saved_notice = true;
                self.message = format!("Saved: {}", name);
                self.refresh_tree();
            }
            Err(e) => {
                self.message = format!("Error: {}", e);
            }
        }
    }

    fn copy(&mut self) {
        if let Some(txt) = self.selected_text() {
            if let Some(cb) = self.clipboard.as_mut() {
                let _ = cb.set_text(txt);
                self.message = String::from("Copied");
            }
        }
    }

    #[allow(dead_code)]
    fn cut(&mut self) {
        if self.selected_text().is_some() {
            self.copy();
            self.delete_selection();
            self.message = String::from("Cut");
        }
    }

    fn paste(&mut self) {
        if let Some(cb) = self.clipboard.as_mut() {
            if let Ok(txt) = cb.get_text() {
                self.insert_str(&txt);
                self.message = String::from("Pasted");
            }
        }
    }

    fn select_all(&mut self) {
        self.anchor = Some(Pos { line: 0, col: 0 });
        let last = self.lines.len() - 1;
        self.cursor = Pos {
            line: last,
            col: self.line_len_chars(last),
        };
        self.message = String::from("Selected all");
    }

    fn find_next(&mut self, from_current: bool) {
        if self.search_query.is_empty() {
            return;
        }
        let total = self.lines.len();
        for offset in 0..total {
            let line_idx = if from_current {
                (self.cursor.line + offset) % total
            } else {
                (self.cursor.line + 1 + offset) % total
            };
            let line = &self.lines[line_idx];
            let start_char = if line_idx == self.cursor.line && offset == 0 {
                if from_current { self.cursor.col } else { (self.cursor.col + 1).min(line.chars().count()) }
            } else {
                0
            };
            let byte_start = Self::char_to_byte(line, start_char);
            if let Some(found_byte) = line[byte_start..].find(&self.search_query) {
                let abs_byte = byte_start + found_byte;
                let col_char = line[..abs_byte].chars().count();
                let q_chars = self.search_query.chars().count();
                self.anchor = Some(Pos { line: line_idx, col: col_char });
                self.cursor = Pos { line: line_idx, col: col_char + q_chars };
                self.message = format!("Found: '{}' at Ln {}, Col {}", self.search_query, line_idx + 1, col_char + 1);
                return;
            }
        }
        self.message = format!("Not found: '{}'", self.search_query);
    }

    fn move_cursor(&mut self, dir: KeyCode, select: bool) {
        if select && self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        } else if !select {
            self.anchor = None;
        }

        match dir {
            KeyCode::Left => {
                if self.cursor.col > 0 {
                    self.cursor.col -= 1;
                } else if self.cursor.line > 0 {
                    self.cursor.line -= 1;
                    self.cursor.col = self.line_len_chars(self.cursor.line);
                }
            }
            KeyCode::Right => {
                let len = self.line_len_chars(self.cursor.line);
                if self.cursor.col < len {
                    self.cursor.col += 1;
                } else if self.cursor.line + 1 < self.lines.len() {
                    self.cursor.line += 1;
                    self.cursor.col = 0;
                }
            }
            KeyCode::Up => {
                if self.cursor.line > 0 {
                    self.cursor.line -= 1;
                    let len = self.line_len_chars(self.cursor.line);
                    self.cursor.col = self.cursor.col.min(len);
                }
            }
            KeyCode::Down => {
                if self.cursor.line + 1 < self.lines.len() {
                    self.cursor.line += 1;
                    let len = self.line_len_chars(self.cursor.line);
                    self.cursor.col = self.cursor.col.min(len);
                }
            }
            KeyCode::Home => self.cursor.col = 0,
            KeyCode::End => self.cursor.col = self.line_len_chars(self.cursor.line),
            _ => {}
        }
    }

    fn handle_mouse(&mut self, mouse: event::MouseEvent) {
        let col = mouse.column as usize;
        let row = mouse.row as usize;
        let header = self.layout.header_rows;
        let body_end = header + self.layout.view_rows;

        if row < header || row >= body_end {
            return;
        }
        let rel_row = row - header;

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if self.layout.tree_width > 0 && col < self.layout.tree_width {
                    let target_idx = self.layout.tree_top + rel_row;
                    if target_idx < self.tree_entries.len() {
                        if self.mode == UiMode::Tree && self.tree_selected == target_idx {
                            self.request_open_tree_selection();
                        } else {
                            self.tree_selected = target_idx;
                            self.mode = UiMode::Tree;
                            self.message = String::from("Tree active (Click again or Enter to open, Tab: Editor)");
                        }
                    }
                } else {
                    self.mode = UiMode::Edit;
                    let line_idx = (self.row_offset + rel_row).min(self.lines.len().saturating_sub(1));
                    let code_x = col.saturating_sub(self.layout.editor_start_x + self.layout.gutter_width);
                    let col_idx = (self.col_offset + code_x).min(self.line_len_chars(line_idx));
                    self.cursor = Pos { line: line_idx, col: col_idx };
                    self.anchor = None;
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if self.mode == UiMode::Edit && col >= self.layout.editor_start_x {
                    if self.anchor.is_none() {
                        self.anchor = Some(self.cursor);
                    }
                    let line_idx = (self.row_offset + rel_row).min(self.lines.len().saturating_sub(1));
                    let code_x = col.saturating_sub(self.layout.editor_start_x + self.layout.gutter_width);
                    let col_idx = (self.col_offset + code_x).min(self.line_len_chars(line_idx));
                    self.cursor = Pos { line: line_idx, col: col_idx };
                }
            }
            MouseEventKind::ScrollUp => {
                if self.layout.tree_width > 0 && col < self.layout.tree_width {
                    self.tree_selected = self.tree_selected.saturating_sub(3);
                } else {
                    self.row_offset = self.row_offset.saturating_sub(3);
                    self.cursor.line = self.cursor.line.saturating_sub(3);
                    let len = self.line_len_chars(self.cursor.line);
                    self.cursor.col = self.cursor.col.min(len);
                }
            }
            MouseEventKind::ScrollDown => {
                if self.layout.tree_width > 0 && col < self.layout.tree_width {
                    let max_idx = self.tree_entries.len().saturating_sub(1);
                    self.tree_selected = (self.tree_selected + 3).min(max_idx);
                } else {
                    let max_line = self.lines.len().saturating_sub(1);
                    self.row_offset = (self.row_offset + 3).min(max_line);
                    self.cursor.line = (self.cursor.line + 3).min(max_line);
                    let len = self.line_len_chars(self.cursor.line);
                    self.cursor.col = self.cursor.col.min(len);
                }
            }
            _ => {}
        }
    }

    fn scroll(&mut self, view_rows: usize, view_cols: usize) {
        if self.cursor.line < self.row_offset {
            self.row_offset = self.cursor.line;
        }
        if self.cursor.line >= self.row_offset + view_rows {
            self.row_offset = self.cursor.line - view_rows + 1;
        }
        if self.cursor.col < self.col_offset {
            self.col_offset = self.cursor.col;
        }
        if self.cursor.col >= self.col_offset + view_cols {
            self.col_offset = self.cursor.col - view_cols + 1;
        }
    }

    fn token_is_comment(lang: LangKind, scope_path: &str, line_text: &str) -> bool {
        let s = scope_path.to_lowercase();
        if s.contains("comment") {
            return true;
        }
        let trimmed = line_text.trim_start();
        match lang {
            LangKind::Python => trimmed.starts_with('#'),
            LangKind::Java | LangKind::Rust | LangKind::C => {
                trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*')
            }
            LangKind::Text => false,
        }
    }

    fn build_char_styles(&self) -> Vec<Vec<StyledChar>> {
        let syntax = self
            .ps
            .find_syntax_by_token(self.lang.syntax_token())
            .unwrap_or_else(|| self.ps.find_syntax_plain_text());
        let theme = &self.ts.themes["base16-ocean.dark"];
        let mut highlighter = HighlightLines::new(syntax, theme);
        let full_text = self.lines.join("\n");
        let mut styled_lines: Vec<Vec<StyledChar>> = Vec::with_capacity(self.lines.len());

        for line_str in LinesWithEndings::from(&full_text) {
            let clean = line_str.trim_end_matches(&['\r', '\n'][..]);
            let mut row_chars: Vec<StyledChar> = Vec::new();
            if let Ok(ranges) = highlighter.highlight_line(clean, &self.ps) {
                for (style, text) in ranges {
                    let fg: SynStyle = style;
                    let col = Color::Rgb {
                        r: fg.foreground.r,
                        g: fg.foreground.g,
                        b: fg.foreground.b,
                    };
                    let scope_str = format!("{:?}", style);
                    let is_c = Self::token_is_comment(self.lang, &scope_str, clean);
                    for ch in text.chars() {
                        row_chars.push(StyledChar {
                            ch,
                            fg: col,
                            is_comment: is_c,
                        });
                    }
                }
            } else {
                for ch in clean.chars() {
                    row_chars.push(StyledChar {
                        ch,
                        fg: Color::White,
                        is_comment: false,
                    });
                }
            }
            styled_lines.push(row_chars);
        }

        while styled_lines.len() < self.lines.len() {
            styled_lines.push(Vec::new());
        }
        styled_lines
    }

    fn draw(&mut self) -> Result<()> {
        let (cols, rows) = terminal::size()?;
        let view_cols = cols as usize;
        let header_rows = 1usize;
        let footer_rows = 2usize;
        let view_rows = (rows as usize).saturating_sub(header_rows + footer_rows).max(1);
        let tree_width = if self.tree_visible && view_cols >= 60 {
            (view_cols / 4).clamp(20, 36)
        } else {
            0
        };
        let editor_start_x = tree_width;
        let editor_cols = view_cols.saturating_sub(tree_width).max(1);
        let gutter_width = self.lines.len().max(1).to_string().len().max(3) + 2;
        let code_cols = editor_cols.saturating_sub(gutter_width).max(1);
        self.scroll(view_rows, code_cols);

        let tree_top = self.tree_selected.saturating_sub(view_rows / 2);
        self.layout = Layout {
            cols: view_cols,
            rows: rows as usize,
            header_rows,
            view_rows,
            tree_width,
            editor_start_x,
            gutter_width,
            code_cols,
            tree_top,
        };

        let styled_lines = self.build_char_styles();
        let sel = self.selection_range();
        let comment_bg = self.theme.comment_bg;
        let comment_fg = self.theme.comment_fg;

        let mut out = BufWriter::with_capacity(65536, stdout());
        queue!(out, cursor::Hide, cursor::MoveTo(0, 0))?;

        let focus_tag = match self.mode {
            UiMode::Tree => "FOCUS: TREE",
            UiMode::Search => "FOCUS: FIND",
            UiMode::ConfirmSwitch => "FOCUS: CONFIRM",
            UiMode::PkgPrompt => "FOCUS: PKG",
            UiMode::Edit => "FOCUS: EDITOR",
        };
        let fname = self.filename.as_deref().unwrap_or("[No Name]");
        let mut header_line = format!(" VIBE | v1b1v | {} | {} ", focus_tag, fname);
        if header_line.chars().count() < view_cols {
            header_line.push_str(&" ".repeat(view_cols - header_line.chars().count()));
        } else {
            header_line = header_line.chars().take(view_cols).collect();
        }
        queue!(
            out,
            SetBackgroundColor(Color::DarkGrey),
            SetForegroundColor(Color::White),
            SetAttribute(Attribute::Bold)
        )?;
        write!(out, "{}", header_line)?;
        queue!(out, ResetColor)?;

        for r in 0..view_rows {
            let screen_y = (header_rows + r) as u16;
            queue!(out, cursor::MoveTo(0, screen_y))?;

            if tree_width > 0 {
                let pane_w = tree_width.saturating_sub(1);
                let t_idx = tree_top + r;
                if t_idx < self.tree_entries.len() {
                    let entry = &self.tree_entries[t_idx];
                    let is_active = self.mode == UiMode::Tree && t_idx == self.tree_selected;
                    if is_active {
                        queue!(
                            out,
                            SetBackgroundColor(Color::White),
                            SetForegroundColor(Color::Black)
                        )?;
                    } else if entry.is_current {
                        queue!(
                            out,
                            SetBackgroundColor(Color::Green),
                            SetForegroundColor(Color::Black)
                        )?;
                    } else if entry.is_dir {
                        queue!(out, ResetColor, SetForegroundColor(Color::Grey))?;
                    } else {
                        queue!(out, ResetColor, SetForegroundColor(Color::White))?;
                    }
                    let mut label: String = entry.label.chars().take(pane_w).collect();
                    let pad = pane_w.saturating_sub(label.chars().count());
                    if pad > 0 {
                        label.push_str(&" ".repeat(pad));
                    }
                    write!(out, "{}", label)?;
                } else {
                    queue!(out, ResetColor)?;
                    write!(out, "{}", " ".repeat(pane_w))?;
                }
                queue!(out, ResetColor, SetForegroundColor(Color::DarkGrey))?;
                write!(out, "|")?;
                queue!(out, ResetColor)?;
            }

            let line_idx = self.row_offset + r;
            if line_idx < self.lines.len() {
                let diag = self.line_diag(&self.lines[line_idx]);
                let diag_bg = match diag {
                    DiagKind::Err => Some(Color::Red),
                    DiagKind::Warn => Some(Color::Yellow),
                    DiagKind::None => None,
                };

                let num_str = format!("{:>width$} | ", line_idx + 1, width = gutter_width - 3);
                if let Some(bg) = diag_bg {
                    queue!(out, SetBackgroundColor(bg), SetForegroundColor(Color::Black))?;
                } else {
                    queue!(out, SetForegroundColor(Color::DarkGrey))?;
                }
                write!(out, "{}", num_str)?;
                if diag_bg.is_none() {
                    queue!(out, ResetColor)?;
                }

                let row_chars = &styled_lines[line_idx];
                let mut written_cols = 0usize;
                for c in 0..code_cols {
                    let char_idx = self.col_offset + c;
                    if char_idx >= row_chars.len() {
                        break;
                    }
                    let pos = Pos {
                        line: line_idx,
                        col: char_idx,
                    };
                    let in_sel = sel.map(|(s, e)| pos >= s && pos < e).unwrap_or(false);
                    let sc = &row_chars[char_idx];
                    let effective_bg = if in_sel {
                        Some(Color::White)
                    } else if let Some(dbg) = diag_bg {
                        Some(dbg)
                    } else if sc.is_comment {
                        if matches!(comment_bg, Color::Reset) { None } else { Some(comment_bg) }
                    } else {
                        if matches!(self.theme.bg, Color::Reset) { None } else { Some(self.theme.bg) }
                    };
                    let effective_fg = if in_sel || diag_bg.is_some() {
                        Color::Black
                    } else if sc.is_comment {
                        comment_fg
                    } else {
                        sc.fg
                    };

                    if let Some(bg) = effective_bg {
                        queue!(out, SetBackgroundColor(bg), SetForegroundColor(effective_fg))?;
                    } else {
                        queue!(out, ResetColor, SetForegroundColor(effective_fg))?;
                    }
                    write!(out, "{}", sc.ch)?;
                    written_cols += 1;
                }

                let rem = code_cols.saturating_sub(written_cols);
                if rem > 0 {
                    if let Some(dbg) = diag_bg {
                        queue!(out, SetBackgroundColor(dbg), SetForegroundColor(Color::Black))?;
                    } else {
                        queue!(out, ResetColor)?;
                    }
                    write!(out, "{}", " ".repeat(rem))?;
                }
                queue!(out, ResetColor)?;
            } else {
                queue!(out, SetForegroundColor(Color::DarkGrey))?;
                let empty_gutter = format!("{:>width$} ~", "", width = gutter_width - 2);
                write!(out, "{}", empty_gutter)?;
                queue!(out, ResetColor)?;
                let rem = editor_cols.saturating_sub(empty_gutter.chars().count());
                if rem > 0 {
                    write!(out, "{}", " ".repeat(rem))?;
                }
            }
        }

        let (err_count, warn_count) = self.count_diags();
        let mode_tag = match self.mode {
            UiMode::Edit => "EDIT",
            UiMode::Search => "FIND",
            UiMode::Tree => "TREE",
            UiMode::ConfirmSwitch => "WARN",
            UiMode::PkgPrompt => "PKG",
        };
        let c_lang = CString::new(self.lang.c_name()).unwrap_or_default();
        let c_mode = CString::new(mode_tag).unwrap_or_default();

        let mut status_buf = [0 as c_char; 192];
        unsafe {
            vibe_format_status(
                status_buf.as_mut_ptr(),
                status_buf.len(),
                self.cursor.line,
                self.cursor.col,
                if self.modified { 1 } else { 0 },
                c_lang.as_ptr(),
                err_count,
                warn_count,
                c_mode.as_ptr(),
            );
        }
        let status_prefix = unsafe { CStr::from_ptr(status_buf.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        let mut status_line = format!("{}| {}", status_prefix, fname);
        if status_line.chars().count() < view_cols {
            status_line.push_str(&" ".repeat(view_cols - status_line.chars().count()));
        } else {
            status_line = status_line.chars().take(view_cols).collect();
        }

        let status_y = (header_rows + view_rows) as u16;
        queue!(
            out,
            cursor::MoveTo(0, status_y),
            SetAttribute(Attribute::Reverse)
        )?;
        write!(out, "{}", status_line)?;
        queue!(out, ResetColor)?;

        let msg_y = status_y + 1;
        queue!(out, cursor::MoveTo(0, msg_y), Clear(ClearType::CurrentLine))?;
        let bottom_text = match self.mode {
            UiMode::Search => format!("Find (Enter: Next, Esc: Cancel): {}", self.search_query),
            UiMode::Tree => String::from("Tree (Tab: Editor, Up/Down: Move, Enter/Click: Open)"),
            UiMode::ConfirmSwitch => self.message.clone(),
            UiMode::PkgPrompt => format!("Package/Lib (pip/cargo/c): {}", self.pkg_query),
            UiMode::Edit => self.message.clone(),
        };
        let msg: String = bottom_text.chars().take(view_cols).collect();
        write!(out, "{}", msg)?;

        if self.mode == UiMode::Edit {
            let screen_x = (editor_start_x + gutter_width + (self.cursor.col - self.col_offset)) as u16;
            let screen_y = (header_rows + (self.cursor.line - self.row_offset)) as u16;
            queue!(out, cursor::MoveTo(screen_x, screen_y), cursor::Show)?;
        } else {
            queue!(out, cursor::Hide)?;
        }
        out.flush()
    }
}

fn normalize_path(raw: &str) -> String {
    let mut s = raw.trim().replace('\\', "/");
    while s.contains("//") {
        s = s.replace("//", "/");
    }
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b'.' && (bytes.len() == 2 || bytes[2] == b'/') {
        let drive = bytes[0] as char;
        let rest = if bytes.len() > 2 { &s[2..] } else { "/" };
        s = format!("{}:{}", drive, rest);
    }
    #[cfg(target_os = "windows")]
    {
        s = s.replace('/', "\\");
    }
    s
}

enum CliCommand {
    Help,
    Dt(Option<String>),
    ConfLoad(Option<String>),
    ConfShow,
    ConfReset,
    ConfInit,
    Lib,
    Ls(String, bool),
    Edit(Option<String>),
    Create(String),
    Rm(String),
    Move(String, String),
}

fn parse_cli() -> CliCommand {
    let mut args = env::args().skip(1);
    let Some(first) = args.next() else {
        return CliCommand::Help;
    };
    let cmd = first.trim().to_lowercase();
    match cmd.as_str() {
        "help" | "--help" | "-h" => return CliCommand::Help,
        "lib" => return CliCommand::Lib,
        "dt" => return CliCommand::Dt(args.next().map(|s| normalize_path(&s))),
        "conf" => {
            let sub = args.next().unwrap_or_default().to_lowercase();
            return match sub.as_str() {
                "load" => CliCommand::ConfLoad(args.next()),
                "show" => CliCommand::ConfShow,
                "reset" => CliCommand::ConfReset,
                "init" => CliCommand::ConfInit,
                _ => CliCommand::ConfShow,
            };
        }
        "ls" => {
            let mut tree = false;
            let mut target = String::from(".");
            for a in args {
                if a == "-t" {
                    tree = true;
                } else {
                    target = normalize_path(&a);
                }
            }
            return CliCommand::Ls(target, tree);
        }
        "cr" => {
            let Some(target) = args.next() else {
                eprintln!("Usage: vibe cr <file>");
                return CliCommand::Help;
            };
            return CliCommand::Create(normalize_path(&target));
        }
        "rm" => {
            let Some(target) = args.next() else {
                eprintln!("Usage: vibe rm <file>");
                return CliCommand::Help;
            };
            return CliCommand::Rm(normalize_path(&target));
        }
        "mv" => {
            let (Some(src), Some(dst)) = (args.next(), args.next()) else {
                eprintln!("Usage: vibe mv <source> <dest>");
                return CliCommand::Help;
            };
            return CliCommand::Move(normalize_path(&src), normalize_path(&dst));
        }
        _ => {}
    }
    if matches!(cmd.as_str(), "edit" | "open" | "quit" | "exit") {
        eprintln!("Reserved subcommand '{}'. Use: vibe <file>", first);
        return CliCommand::Help;
    }
    CliCommand::Edit(Some(normalize_path(&first)))
}

fn print_tree_dir(dir: &Path, prefix: &str, depth: usize) {
    if depth > 4 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<_> = rd.filter_map(|e| e.ok()).collect();
    items.sort_by_key(|e| {
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        (!is_dir, e.file_name().to_string_lossy().to_lowercase())
    });
    let total = items.len();
    for (i, entry) in items.into_iter().enumerate() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "target" || name == ".git" {
            continue;
        }
        let last = i + 1 == total;
        let branch = if last { "`-- " } else { "|-- " };
        let next_prefix = if last { "    " } else { "|   " };
        let p = entry.path();
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        println!("{}{}{}{}", prefix, branch, name, if is_dir { "/" } else { "" });
        if is_dir {
            print_tree_dir(&p, &format!("{}{}", prefix, next_prefix), depth + 1);
        }
    }
}

fn run_ls(target: &str, as_tree: bool) -> Result<()> {
    let p = Path::new(target);
    if !p.exists() {
        eprintln!("Path not found: {}", target);
        return Ok(());
    }
    if as_tree {
        println!("{}", p.display());
        if p.is_dir() {
            print_tree_dir(p, "", 0);
        }
        return Ok(());
    }
    if p.is_file() {
        println!("{}", p.display());
        return Ok(());
    }
    let mut items: Vec<_> = fs::read_dir(p)?.filter_map(|e| e.ok()).collect();
    items.sort_by_key(|e| {
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        (!is_dir, e.file_name().to_string_lossy().to_lowercase())
    });
    for entry in items {
        let name = entry.file_name().to_string_lossy().to_string();
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            println!("{}/", name);
        } else {
            println!("{}", name);
        }
    }
    Ok(())
}

fn run_lib_manager() -> Result<()> {
    use std::io::{self, BufRead};
    let stdin = io::stdin();
    let mut handle = stdin.lock();

    println!("VIBE 1b1v - Library / Package Manager");
    println!("1) pip (Python)");
    println!("2) cargo (Rust)");
    print!("Select manager [1/2]: ");
    stdout().flush()?;
    let mut mgr = String::new();
    handle.read_line(&mut mgr)?;
    let mgr = mgr.trim();

    println!("1) install");
    println!("2) uninstall");
    print!("Select action [1/2]: ");
    stdout().flush()?;
    let mut action = String::new();
    handle.read_line(&mut action)?;
    let action = action.trim();

    print!("Package name: ");
    stdout().flush()?;
    let mut pkg = String::new();
    handle.read_line(&mut pkg)?;
    let pkg = pkg.trim();
    if pkg.is_empty() {
        eprintln!("Package name cannot be empty.");
        return Ok(());
    }

    let status = match (mgr, action) {
        ("1", "1") => Command::new("python3")
            .args(["-m", "pip", "install", pkg])
            .status()
            .or_else(|_| Command::new("pip").args(["install", pkg]).status()),
        ("1", "2") => Command::new("python3")
            .args(["-m", "pip", "uninstall", "-y", pkg])
            .status()
            .or_else(|_| Command::new("pip").args(["uninstall", "-y", pkg]).status()),
        ("2", "1") => Command::new("cargo").args(["add", pkg]).status(),
        ("2", "2") => Command::new("cargo").args(["remove", pkg]).status(),
        _ => {
            eprintln!("Invalid selection.");
            return Ok(());
        }
    };

    match status {
        Ok(s) if s.success() => println!("Done."),
        Ok(s) => eprintln!("Command exited with status: {}", s),
        Err(e) => eprintln!("Failed to run command: {}", e),
    }
    Ok(())
}

fn format_system_time(t: std::io::Result<std::time::SystemTime>) -> String {
    match t {
        Ok(st) => match st.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => format!("unix:{}s", d.as_secs()),
            Err(_) => String::from("pre-epoch"),
        },
        Err(_) => String::from("unavailable"),
    }
}

fn detect_license_hint(path: &Path, is_binary: bool) -> String {
    if is_binary {
        return String::from("Unknown (not embedded in binary)");
    }

    if let Ok(content) = fs::read_to_string(path) {
        let head: String = content
            .lines()
            .take(25)
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if head.contains("mit license") || head.contains("spdx-license-identifier: mit") {
            return String::from("MIT (header)");
        }
        if head.contains("apache-2.0") || head.contains("apache license") {
            return String::from("Apache-2.0 (header)");
        }
        if head.contains("gpl") {
            return String::from("GPL (header)");
        }
    }

    if let Some(parent) = path.parent() {
        let dir = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        for cand in ["LICENSE", "LICENSE.md", "LICENSE.txt"] {
            let lic_path = dir.join(cand);
            if let Ok(lic) = fs::read_to_string(&lic_path) {
                let l = lic.to_lowercase();
                if l.contains("mit license") {
                    return format!("MIT ({})", cand);
                }
                if l.contains("apache") {
                    return format!("Apache-2.0 ({})", cand);
                }
            }
        }
    }

    String::from("Unknown (no license found)")
}

#[cfg(target_os = "windows")]
fn detect_maker_hint(path: &Path, is_binary: bool) -> String {
    if is_binary {
        let escaped = path.to_string_lossy().replace('\'', "''");
        let ps_cmd = format!(
            "$sig = Get-AuthenticodeSignature -LiteralPath '{}'; \
             if ($sig.SignerCertificate) {{ $sig.SignerCertificate.Subject }} \
             else {{ (Get-Item -LiteralPath '{}').VersionInfo.CompanyName }}",
            escaped, escaped
        );
        if let Ok(out) = Command::new("powershell")
            .args(["-NoProfile", "-Command", &ps_cmd])
            .output()
        {
            let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !val.is_empty() {
                return val;
            }
        }
        return String::from("Unknown (unsigned / no metadata)");
    }

    if let Ok(content) = fs::read_to_string(path) {
        for line in content.lines().take(30) {
            let low = line.to_lowercase();
            if low.contains("copyright") || low.contains("author") || low.contains("coil foundation") {
                return line.trim().to_string();
            }
        }
    }

    String::from("Unknown (no maker metadata)")
}

#[cfg(not(target_os = "windows"))]
fn detect_maker_hint(path: &Path, is_binary: bool) -> String {
    if !is_binary {
        if let Ok(content) = fs::read_to_string(path) {
            for line in content.lines().take(30) {
                let low = line.to_lowercase();
                if low.contains("copyright") || low.contains("author") || low.contains("coil foundation") {
                    return line.trim().to_string();
                }
            }
        }
    }
    String::from("Unknown (no maker metadata)")
}

fn run_dt(target: Option<&str>) -> Result<()> {
    let c_reset = "\x1b[0m";
    let c_bold = "\x1b[1m";
    let c_cyan = "\x1b[36m";
    let c_pink = "\x1b[38;5;197m";
    let c_green = "\x1b[32m";
    let c_yellow = "\x1b[33m";
    let c_dim = "\x1b[90m";

    let Some(raw) = target else {
        println!("{}{}VIBE 1b1v - Detail / Inspector (vibe dt){}", c_bold, c_pink, c_reset);
        println!("  {}Usage:{} vibe dt <file_or_path>", c_cyan, c_reset);
        println!("  {}Shows:{} type, language, compiled/interpreted, dates, license, maker", c_dim, c_reset);
        return Ok(());
    };

    let path = Path::new(raw);
    if !path.exists() {
        eprintln!("{}dt error:{} path not found: {}", c_yellow, c_reset, raw);
        return Ok(());
    }

    let meta = fs::metadata(path)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    let (kind, lang, compiled_state) = if meta.is_dir() {
        ("Directory", "N/A", "Not applicable (folder)")
    } else {
        match ext.as_str() {
            "rs" => ("Source file", "Rust", "Compiled (native via rustc/cargo)"),
            "c" | "h" => ("Source file", "C", "Compiled (native via gcc/clang/cc)"),
            "cpp" | "cc" | "cxx" | "hpp" => ("Source file", "C++", "Compiled (native)"),
            "java" => ("Source file", "Java", "Compiled to bytecode (javac -> JVM)"),
            "py" => ("Script / Source", "Python", "Interpreted / Bytecode (no ahead-of-time compile)"),
            "js" | "ts" | "mjs" => ("Script / Source", "JavaScript/TypeScript", "Interpreted / JIT"),
            "sh" | "bash" | "zsh" => ("Shell script", "POSIX/Bash/Zsh", "Interpreted"),
            "bat" | "cmd" => ("Batch script", "Windows CMD", "Interpreted"),
            "ps1" => ("PowerShell script", "PowerShell", "Interpreted"),
            "exe" | "dll" | "so" | "dylib" => ("Binary executable/library", "Native Machine Code", "Compiled (already built)"),
            "class" | "jar" => ("JVM artifact", "Java Bytecode", "Compiled (bytecode)"),
            "toml" | "json" | "yaml" | "yml" | "md" | "txt" => ("Config / Text / Doc", "Markup/Data", "Not compiled"),
            _ => ("File", "Unknown / Generic", "Unknown"),
        }
    };

    let created = format_system_time(meta.created());
    let modified = format_system_time(meta.modified());
    let is_binary = matches!(
        ext.as_str(),
        "exe" | "dll" | "so" | "dylib" | "class" | "jar"
    );
    let license = detect_license_hint(path, is_binary);
    let maker = detect_maker_hint(path, is_binary);

    println!("{}{}=== VIBE 1b1v File Details ==={}", c_bold, c_pink, c_reset);
    println!("  {}File       :{} {}", c_cyan, c_reset, path.display());
    println!("  {}Type       :{} {}", c_cyan, c_reset, kind);
    println!("  {}Language   :{} {}", c_cyan, c_reset, lang);
    println!("  {}Compiled   :{} {}{}{}", c_cyan, c_reset, c_green, compiled_state, c_reset);
    println!("  {}Size       :{} {} bytes", c_cyan, c_reset, meta.len());
    println!("  {}Created    :{} {}", c_cyan, c_reset, created);
    println!("  {}Modified   :{} {}", c_cyan, c_reset, modified);
    println!("  {}License    :{} {}{}{}", c_cyan, c_reset, c_yellow, license, c_reset);
    println!("  {}Maker      :{} {}", c_cyan, c_reset, maker);
    Ok(())
}

fn print_help() {
    println!("VIBE 1b1v");
    println!();
    println!("Usage:");
    println!("  vibe help                   Show this help guide");
    println!("  vibe <file>                 Open or create a file");
    println!("  vibe cr <file>              Create parent directories/file and open");
    println!("  vibe rm <file>              Remove a file or directory");
    println!("  vibe mv <source> <dest>     Move or rename a file or directory");
    println!("  vibe ls [dir]               List files in current or given folder");
    println!("  vibe ls -t [dir]            Show directory tree for current or given folder");
    println!("  \x1b[33mvibe lib\x1b[0m                    Open interactive pip/cargo install & uninstall manager");
    println!("  \x1b[33mvibe dt [file]\x1b[0m              Show file type, language, compiled state, dates, license & maker");
    println!("  \x1b[33mvibe conf load <path|url>\x1b[0m   Load .vibeconf JSON theme (local file or GitHub link)");
    println!("  \x1b[33mvibe conf show\x1b[0m              Show active .vibeconf theme JSON");
    println!("  \x1b[33mvibe conf init\x1b[0m              Generate a starter .vibeconf in current directory");
    println!("  \x1b[33mvibe conf reset\x1b[0m             Reset to built-in VIBE default theme");
    println!();
    println!("Editor Shortcuts (Ctrl Guide):");
    println!("  Ctrl+S    Save file");
    println!("  Ctrl+X    Quit editor");
    println!("  Ctrl+F    Find text (Enter: next, Esc: cancel)");
    println!("  Ctrl+L    Show cursor coordinates and line/column count");
    println!("  Ctrl+A    Select all text");
    println!("  Ctrl+C    Copy selection to system clipboard");
    println!("  Ctrl+V    Paste from system clipboard");
    println!("  Ctrl+Z    Undo last edit");
    println!("  Ctrl+T    Toggle Tree panel open/close");
    println!("  Tab       Switch focus between Editor and Tree");
    println!("  Ctrl+R    Run current file (separate window)");
    println!("  Ctrl+B    Build/compile current file (separate window)");
    println!("  Ctrl+D    Debug current file (separate window)");
    println!("  Ctrl+K    Install package/library (pip/cargo/hint)");
    println!("  Ctrl+H    Show Ctrl shortcut guide in bottom bar");
}

fn run_create(target: &str) -> Result<()> {
    let p = Path::new(target);
    if let Some(parent) = p.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    if !p.exists() {
        fs::File::create(p)?;
    }
    run_edit(Some(target.to_string()))
}

fn run_rm(target: &str) -> Result<()> {
    let p = Path::new(target);
    if !p.exists() {
        eprintln!("File not found: {}", target);
        return Ok(());
    }
    if p.is_dir() {
        fs::remove_dir_all(p)?;
    } else {
        fs::remove_file(p)?;
    }
    println!("Removed: {}", target);
    Ok(())
}

fn run_move(src: &str, dst: &str) -> Result<()> {
    let src_path = Path::new(src);
    if !src_path.exists() {
        eprintln!("Source not found: {}", src);
        return Ok(());
    }
    let dst_path = Path::new(dst);
    let final_dst = if dst_path.is_dir() {
        if let Some(fname) = src_path.file_name() {
            dst_path.join(fname)
        } else {
            dst_path.to_path_buf()
        }
    } else {
        if let Some(parent) = dst_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        dst_path.to_path_buf()
    };
    fs::rename(src_path, &final_dst)?;
    println!("Moved: {} -> {}", src, final_dst.display());
    Ok(())
}

fn run_edit(filename: Option<String>) -> Result<()> {
    let mut editor = Editor::new(filename);

    terminal::enable_raw_mode()?;
    let mut out = stdout();
    queue!(out, EnterAlternateScreen, EnableMouseCapture)?;
    out.flush()?;

    let res = (|| -> Result<()> {
        loop {
            editor.draw()?;
            match event::read()? {
                Event::Mouse(mouse) => {
                    editor.handle_mouse(mouse);
                }
                Event::Key(key) => {
                    if key.kind != KeyEventKind::Press {
                        continue;
                    }
                    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
                    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
                    let key_char = match key.code {
                        KeyCode::Char(c) => Some(c.to_ascii_lowercase()),
                        _ => None,
                    };

                    match editor.mode {
                        UiMode::ConfirmSwitch => match key.code {
                            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                                if let Some(target) = editor.pending_open.take() {
                                    editor.load_file_path(&target);
                                } else {
                                    editor.mode = UiMode::Edit;
                                }
                            }
                            KeyCode::Char('s') | KeyCode::Char('S') => {
                                editor.save();
                                if let Some(target) = editor.pending_open.take() {
                                    editor.load_file_path(&target);
                                } else {
                                    editor.mode = UiMode::Edit;
                                }
                            }
                            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                                editor.pending_open = None;
                                editor.mode = UiMode::Edit;
                                editor.message = String::from("Switch cancelled");
                            }
                            _ => {}
                        },
                        UiMode::PkgPrompt => match key.code {
                            KeyCode::Esc => {
                                editor.mode = UiMode::Edit;
                                editor.message = String::from("Package prompt cancelled");
                            }
                            KeyCode::Enter => {
                                editor.mode = UiMode::Edit;
                                editor.install_package();
                            }
                            KeyCode::Backspace => {
                                editor.pkg_query.pop();
                            }
                            KeyCode::Char(c) => {
                                if !ctrl {
                                    editor.pkg_query.push(c);
                                }
                            }
                            _ => {}
                        },
                        UiMode::Search => match key.code {
                            KeyCode::Esc => {
                                editor.mode = UiMode::Edit;
                            }
                            KeyCode::Enter => {
                                editor.mode = UiMode::Edit;
                                editor.find_next(false);
                            }
                            KeyCode::Backspace => {
                                editor.search_query.pop();
                                editor.find_next(true);
                            }
                            KeyCode::Char(c) => {
                                if !ctrl {
                                    editor.search_query.push(c);
                                    editor.find_next(true);
                                }
                            }
                            _ => {}
                        },
                        UiMode::Tree => match key.code {
                            KeyCode::Tab | KeyCode::Esc => {
                                editor.toggle_tab_focus();
                            }
                            KeyCode::Char('t') if ctrl => {
                                editor.toggle_tree_visible();
                            }
                            KeyCode::Char('x') if ctrl => break,
                            KeyCode::Up => {
                                if editor.tree_selected > 0 {
                                    editor.tree_selected -= 1;
                                }
                            }
                            KeyCode::Down => {
                                if editor.tree_selected + 1 < editor.tree_entries.len() {
                                    editor.tree_selected += 1;
                                }
                            }
                            KeyCode::Enter => {
                                editor.request_open_tree_selection();
                            }
                            _ => {}
                        },
                        UiMode::Edit => match (ctrl, key_char, key.code) {
                            (true, Some('x'), _) => break,
                            (true, Some('l'), _) => {
                                let total_lines = editor.lines.len();
                                let cur_line = editor.cursor.line + 1;
                                let cur_col = editor.cursor.col + 1;
                                let line_cols = editor.line_len_chars(editor.cursor.line);
                                editor.message = format!(
                                    "Coord: Ln {}/{}, Col {}/{}",
                                    cur_line, total_lines, cur_col, line_cols
                                );
                            }
                            (true, Some('s'), _) => editor.save(),
                            (true, Some('r'), _) => {
                                editor.run_current_file();
                                let _ = terminal::enable_raw_mode();
                                let _ = crossterm::execute!(stdout(), EnterAlternateScreen, EnableMouseCapture);
                            }
                            (true, Some('b'), _) => {
                                editor.build_current_file();
                                let _ = terminal::enable_raw_mode();
                                let _ = crossterm::execute!(stdout(), EnterAlternateScreen, EnableMouseCapture);
                            }
                            (true, Some('d'), _) => {
                                editor.debug_current_file();
                                let _ = terminal::enable_raw_mode();
                                let _ = crossterm::execute!(stdout(), EnterAlternateScreen, EnableMouseCapture);
                            }
                            (true, Some('k'), _) => {
                                editor.mode = UiMode::PkgPrompt;
                                editor.pkg_query.clear();
                            }
                            (true, Some('h'), _) => {
                                editor.message = String::from("^S:Save ^X:Quit ^R:Run ^B:Build ^D:Debug ^K:Pkg ^F:Find ^L:Coord ^A:All ^C:Copy ^V:Paste ^Z:Undo ^T/Tab:Tree");
                            }
                            (true, Some('f'), _) => {
                                editor.mode = UiMode::Search;
                                editor.search_query.clear();
                            }
                            (true, Some('t'), _) => {
                                editor.toggle_tree_visible();
                            }
                            (_, _, KeyCode::Tab) => {
                                editor.toggle_tab_focus();
                            }
                            (true, Some('a'), _) => editor.select_all(),
                            (true, Some('c'), _) => editor.copy(),
                            (true, Some('v'), _) => editor.paste(),
                            (true, Some('z'), _) => editor.undo(),
                            (_, _, KeyCode::Left)
                            | (_, _, KeyCode::Right)
                            | (_, _, KeyCode::Up)
                            | (_, _, KeyCode::Down)
                            | (_, _, KeyCode::Home)
                            | (_, _, KeyCode::End) => editor.move_cursor(key.code, shift),
                            (_, _, KeyCode::Enter) => editor.insert_str("\n"),
                            (_, _, KeyCode::Backspace) => editor.backspace(),
                            (_, _, KeyCode::Delete) => editor.delete_char(),
                            (false, _, KeyCode::Char(c)) => editor.insert_str(&c.to_string()),
                            _ => {}
                        },
                    }
                }
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
        Ok(())
    })();

    queue!(out, DisableMouseCapture, LeaveAlternateScreen, cursor::Show)?;
    out.flush()?;
    terminal::disable_raw_mode()?;
    res
}

fn main() -> Result<()> {
    match parse_cli() {
        CliCommand::Help => {
            print_help();
            Ok(())
        }
        CliCommand::Lib => run_lib_manager(),
        CliCommand::Dt(target) => run_dt(target.as_deref()),
        CliCommand::ConfLoad(src) => run_conf_load(src.as_deref()),
        CliCommand::ConfShow => run_conf_show(),
        CliCommand::ConfReset => run_conf_reset(),
        CliCommand::ConfInit => run_conf_init(),
        CliCommand::Ls(target, as_tree) => run_ls(&target, as_tree),
        CliCommand::Edit(fname) => run_edit(fname),
        CliCommand::Create(target) => run_create(&target),
        CliCommand::Rm(target) => run_rm(&target),
        CliCommand::Move(src, dst) => run_move(&src, &dst),
    }
}