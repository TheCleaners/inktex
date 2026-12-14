/* The C ABI from plain C: the generated header compiles as C, links
 * against the static library, and behaves as documented.
 * SPDX-License-Identifier: MIT OR Apache-2.0 */
#define _POSIX_C_SOURCE 200809L
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "inktex.h"

static int failures;

static void check(const char *what, int ok) {
    printf("%s  %s\n", ok ? "ok  " : "FAIL", what);
    if (!ok)
        failures++;
}

static void type(InktexTex *t, const char *keys, char *committed, size_t size) {
    for (const char *k = keys; *k; k++) {
        uint32_t sym = (unsigned char)*k;
        inktex_tex_process_key(t, sym, 0);
        strncat(committed, inktex_tex_commit(t), size - strlen(committed) - 1);
    }
}

static void write_settings(const char *dir, const char *text) {
    char path[256];
    snprintf(path, sizeof path, "%s/inktex", dir);
    mkdir(path, 0700);
    snprintf(path, sizeof path, "%s/inktex/config.toml", dir);
    FILE *f = fopen(path, "w");
    if (f) {
        fputs(text, f);
        fclose(f);
    }
}

/* Settings: read when a handle is made, and again when they change. */
static void settings(const char *dir) {
    char out[64] = "";
    write_settings(dir, "[tex]\nscripts = false\n");
    InktexTex *t = inktex_tex_new();
    check("settings: scripts off, ^ passes", !inktex_tex_process_key(t, '^', 0));
    check("settings: unchanged, nothing applied", !inktex_tex_reload_settings(t));
    write_settings(dir, "[tex]\nscripts = true\npage_size = 3\n");
    check("settings: a change is applied", inktex_tex_reload_settings(t));
    check("settings: page size", inktex_tex_page_size(t) == 3);
    type(t, "^2", out, sizeof out);
    check("settings: scripts on, ^2 makes a superscript", strcmp(out, "\xc2\xb2") == 0);
    type(t, "\\al", out, sizeof out);
    write_settings(dir, "[tex]\nscripts = false\n");
    check("settings: not applied while composing", !inktex_tex_reload_settings(t));
    inktex_tex_reset(t);
    check("settings: applied after", inktex_tex_reload_settings(t));
    check("settings: null handle", !inktex_tex_reload_settings(NULL));
    inktex_tex_free(t);
}

int main(void) {
    char out[64] = "";
    /* Never the user's own settings. */
    char dir[] = "/tmp/inktex-capi-test-XXXXXX";
    if (!mkdtemp(dir) || setenv("XDG_CONFIG_HOME", dir, 1) != 0) {
        perror("capi_test");
        return 1;
    }
    InktexTex *t = inktex_tex_new();
    check("version", strlen(inktex_version()) > 0);
    type(t, "\\to", out, sizeof out);
    check("preedit", strcmp(inktex_tex_preedit(t), "\\to") == 0);
    check("candidates", inktex_tex_candidate_count(t) > 0);
    check("no highlight", inktex_tex_cursor(t) == -1);
    check("shift alone ignored", !inktex_tex_process_key(t, 0xffe1, INKTEX_MOD_SHIFT));
    type(t, " ", out, sizeof out);
    check("commit", strcmp(out, "\xe2\x86\x92 ") == 0); /* "→ " */
    check("ctrl passes on", !inktex_tex_process_key(t, 'c', INKTEX_MOD_CONTROL));
    inktex_tex_free(t);
    inktex_tex_free(NULL);
    check("null handle", inktex_tex_candidate_count(NULL) == 0);
    /* Shift+1 is "!" on a US layout; by its evdev code it is still 1. */
    check("shift digit by position",
          inktex_shortcut_matches_key("<Shift>1", '!', 2, INKTEX_MOD_SHIFT));
    check("shift held after its press",
          inktex_held_after(0xffe1, false, 0) == INKTEX_MOD_SHIFT);
    check("other keys hold nothing", inktex_held_after('a', false, 0) == -1);
    check("alt held after its press",
          inktex_held_after(0xffe9, false, INKTEX_MOD_SHIFT) ==
              (INKTEX_MOD_SHIFT | INKTEX_MOD_ALT));
    settings(dir);
    char path[256];
    snprintf(path, sizeof path, "%s/inktex/config.toml", dir);
    unlink(path);
    snprintf(path, sizeof path, "%s/inktex", dir);
    rmdir(path);
    rmdir(dir);
    return failures ? 1 : 0;
}
