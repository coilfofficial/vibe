import sys
from pathlib import Path

def detect_language(path_str, sample):
    ext = Path(path_str).suffix.lower() if path_str else ""
    scores = {"python": 0, "java": 0, "rust": 0, "c": 0}
    ext_map = {".py": "python", ".java": "java", ".rs": "rust", ".c": "c", ".h": "c"}
    if ext in ext_map:
        scores[ext_map[ext]] += 40
    lines = sample.splitlines()
    for line in lines:
        s = line.strip()
        if not s:
            continue
        if s.startswith(("def ", "class ", "import ", "from ", "async def ", "@")):
            scores["python"] += 12
        if "print(" in s and ";" not in s:
            scores["python"] += 6
        if s.startswith(("public class ", "private ", "protected ", "package ", "import java.")):
            scores["java"] += 15
        if "System.out.println" in s or "String[] args" in s:
            scores["java"] += 18
        if s.startswith(("fn ", "pub fn ", "impl ", "use ", "mod ", "let mut ", "cargo")):
            scores["rust"] += 14
        if "println!(" in s or "::" in s or "->" in s:
            scores["rust"] += 10
        if s.startswith(("#include", "#define", "typedef ", "struct ")):
            scores["c"] += 15
        if "printf(" in s or "malloc(" in s or "int main(" in s:
            scores["c"] += 14
    best_lang = max(scores, key=scores.get)
    if scores[best_lang] == 0:
        return ext_map.get(ext, "text")
    return best_lang

if __name__ == "__main__":
    p = sys.argv[1] if len(sys.argv) > 1 else ""
    data = sys.stdin.read()
    print(detect_language(p, data))
