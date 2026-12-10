/* The C ABI from plain C: the generated header compiles as C, links
 * against the static library, and behaves as documented.
 * SPDX-License-Identifier: MIT OR Apache-2.0 */
#include <stdio.h>
#include <string.h>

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

int main(void) {
    char out[64] = "";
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
    return failures ? 1 : 0;
}
