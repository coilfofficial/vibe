#include <stdio.h>
#include <stddef.h>
#include <string.h>

typedef enum {
    VIBE_DIAG_NONE = 0,
    VIBE_DIAG_WARN = 1,
    VIBE_DIAG_ERR  = 2
} VibeDiagKind;

void vibe_format_status(
    char *buf,
    size_t buf_size,
    size_t line,
    size_t col,
    int modified,
    const char *lang,
    size_t err_count,
    size_t warn_count,
    const char *mode_tag
) {
    snprintf(
        buf,
        buf_size,
        " VIBE 1b1v | %s | Ln %zu, Col %zu | E:%zu W:%zu | %s | %s ",
        lang ? lang : "text",
        line + 1,
        col + 1,
        err_count,
        warn_count,
        modified ? "[*]" : "[ ]",
        mode_tag ? mode_tag : "EDIT"
    );
}

int vibe_classify_line(const char *line, const char *lang) {
    if (!line) return VIBE_DIAG_NONE;

    size_t len = strlen(line);
    size_t i = 0;
    while (i < len && (line[i] == ' ' || line[i] == '\t')) {
        i++;
    }
    if (i == len) return VIBE_DIAG_NONE;

    if (strstr(line, "TODO") != NULL || strstr(line, "FIXME") != NULL || strstr(line, "WARN") != NULL) {
        return VIBE_DIAG_WARN;
    }

    if (strstr(line, "ERROR") != NULL || strstr(line, "PANIC") != NULL || strstr(line, "UNDEFINED") != NULL) {
        return VIBE_DIAG_ERR;
    }

    int braces = 0;
    int parens = 0;
    int brackets = 0;
    int in_str = 0;
    char quote = 0;
    for (size_t k = 0; k < len; k++) {
        char c = line[k];
        if (in_str) {
            if (c == '\\' && k + 1 < len) {
                k++;
                continue;
            }
            if (c == quote) {
                in_str = 0;
            }
            continue;
        }
        if (c == '"' || c == '\'') {
            in_str = 1;
            quote = c;
            continue;
        }
        if (c == '{') braces++;
        else if (c == '}') braces--;
        else if (c == '(') parens++;
        else if (c == ')') parens--;
        else if (c == '[') brackets++;
        else if (c == ']') brackets--;
    }

    if (in_str || braces != 0 || parens != 0 || brackets != 0) {
        return VIBE_DIAG_ERR;
    }

    if (lang && strcmp(lang, "c") == 0) {
        if (line[i] != '#' && line[len - 1] != ';' && line[len - 1] != '{' && line[len - 1] != '}') {
            if (strstr(line, "if ") == NULL && strstr(line, "for ") == NULL && strstr(line, "while ") == NULL) {
                return VIBE_DIAG_WARN;
            }
        }
    }

    if (lang && strcmp(lang, "python") == 0) {
        if (len > 0 && line[len - 1] == ';') {
            return VIBE_DIAG_WARN;
        }
    }

    return VIBE_DIAG_NONE;
}
