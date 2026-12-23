import java.nio.charset.StandardCharsets;
import java.util.Locale;

public class VibeDetect {
    public static void main(String[] args) throws Exception {
        String pathStr = args.length > 0 ? args[0] : "";
        byte[] raw = System.in.readAllBytes();
        String sample = new String(raw, StandardCharsets.UTF_8);
        String lower = pathStr.toLowerCase(Locale.ROOT);

        int py = 0, javaScore = 0, rust = 0, cScore = 0;
        if (lower.endsWith(".py")) py += 40;
        else if (lower.endsWith(".java")) javaScore += 40;
        else if (lower.endsWith(".rs")) rust += 40;
        else if (lower.endsWith(".c") || lower.endsWith(".h")) cScore += 40;

        for (String line : sample.split("\\R")) {
            String s = line.trim();
            if (s.startsWith("def ") || s.startsWith("from ") || s.contains("print(")) py += 12;
            if (s.startsWith("public class ") || s.contains("System.out.") || s.contains("import java.")) javaScore += 16;
            if (s.startsWith("fn ") || s.startsWith("pub fn ") || s.contains("println!(") || s.contains("::")) rust += 14;
            if (s.startsWith("#include") || s.contains("printf(") || s.contains("int main(")) cScore += 15;
        }

        String best = "text";
        int max = 0;
        if (py > max) { max = py; best = "python"; }
        if (javaScore > max) { max = javaScore; best = "java"; }
        if (rust > max) { max = rust; best = "rust"; }
        if (cScore > max) { max = cScore; best = "c"; }

        if (max == 0 && !pathStr.isEmpty()) {
            if (lower.endsWith(".py")) best = "python";
            else if (lower.endsWith(".java")) best = "java";
            else if (lower.endsWith(".rs")) best = "rust";
            else if (lower.endsWith(".c") || lower.endsWith(".h")) best = "c";
        }
        System.out.println(best);
    }
}
