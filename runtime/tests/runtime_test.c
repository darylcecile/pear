#define _GNU_SOURCE
#define _POSIX_C_SOURCE 200809L
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif
#define _DEFAULT_SOURCE
#include <assert.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include <signal.h>

#if defined(PEAR_ASYNC) && !defined(__wasm__)
#include <stdatomic.h>
#include "../pear_scheduler.h"
/* Refuse the Nth registration without exhausting real host resources. */
static atomic_int reject_wait, reject_block, reject_start;
static int reject_registration(atomic_int *count) {
    int remaining = atomic_load(count);
    while (remaining > 0) {
        if (atomic_compare_exchange_weak(count, &remaining, remaining - 1)) return remaining == 1;
    }
    return 0;
}
#define pear_scheduler_wait(...) (!reject_registration(&reject_wait) && pear_scheduler_wait(__VA_ARGS__))
#define pear_scheduler_block(...) (!reject_registration(&reject_block) && pear_scheduler_block(__VA_ARGS__))
#define pear_scheduler_start(...) (!reject_registration(&reject_start) && pear_scheduler_start(__VA_ARGS__))
#endif

/* Fail one allocation at a time to exercise deterministic error cleanup. */
static long fail_allocation = -1;
static void *test_malloc(size_t n) {
    if (fail_allocation == 0) { fail_allocation = -1; return NULL; }
    if (fail_allocation > 0) --fail_allocation;
    return malloc(n);
}
static void *test_calloc(size_t n, size_t size) {
    if (fail_allocation == 0) { fail_allocation = -1; return NULL; }
    if (fail_allocation > 0) --fail_allocation;
    return calloc(n, size);
}
static void *test_realloc(void *p, size_t n) {
    if (fail_allocation == 0) { fail_allocation = -1; return NULL; }
    if (fail_allocation > 0) --fail_allocation;
    return realloc(p, n);
}
#define malloc test_malloc
#define calloc test_calloc
#define realloc test_realloc
#include "../pear_runtime.c"
#undef malloc
#undef calloc
#undef realloc
#undef pear_scheduler_wait
#undef pear_scheduler_block
#undef pear_scheduler_start

static PearContext *c;
static PearFrame *f;
static unsigned cases;
#define O(value) pear_frame_track(f, (value))
#define I(value) O(pear_int(value))
#define N(value) O(pear_nat(value))
#define S(value) O(pear_string(value, strlen(value)))
#define B(name, ...) O(pear_builtin(c, name, sizeof((PearValue *[]){__VA_ARGS__}) / sizeof(PearValue *), (PearValue *[]){__VA_ARGS__}))
#define CHECK(test) do { if (!(test)) { fprintf(stderr, "%s:%d: %s [%s]\n", __FILE__, __LINE__, #test, pear_context_error(c)); abort(); } } while (0)
static void start(void) { c = pear_context_new(); CHECK(c); f = pear_frame_new(c); CHECK(f); ++cases; }
static void finish(void) {
    CHECK(!pear_context_failed(c)); pear_frame_free(f); pear_context_free(c); c = NULL; f = NULL;
}
static void clear_error(void) { CHECK(pear_context_failed(c)); c->error[0] = 0; }
static const PearValue *ok(PearValue *result) { CHECK(result && pear_result_is_ok(c, result)); return pear_result_value(c, result); }
static void err(PearValue *result) { CHECK(result && !pear_result_is_ok(c, result)); CHECK(pear_tag(pear_result_value(c, result)) == PEAR_OBJECT); }
static int64_t integer(const PearValue *v) { return pear_as_int(c, v); }
static void text_at(int line, const PearValue *v, const char *expected) {
    size_t n; const char *s = pear_as_string(c, v, &n);
    if (n == strlen(expected) && !memcmp(s, expected, n)) return;
    fprintf(stderr, "%s:%d: expected '%s', got '%.*s' [%s]\n", __FILE__, line, expected, (int)n, s, pear_context_error(c));
    abort();
}
#define text(value, expected) text_at(__LINE__, value, expected)
static PearValue *compile_regex(const char *pattern) {
    PearValue *result = B("std.regex.compile", S(pattern));
    CHECK(pear_result_is_ok(c, result));
    return O(pear_result_take(c, result));
}
static void regex_values(void) {
    start();
    const struct { const char *pattern, *yes, *no; } rules[] = {
        {"^(pear|plum)s?$", "plums", "pear\n"},
        {"a(b|c)*d+|xy", "xxabcbdd", "acb"},
        {"^.$", "🍐", "é"},
        {"^[é-ê🍐]+[^0-9]$", "êé🍐中", "🍐7"},
        {"^\\w+\\s\\d+\\W\\D\\S$", "_aZ9\t42!ñx", "é 2!aa"},
        {"^[\\d-]+[a-]\\n\\r\\t$", "3--a\n\r\t", "2b\n\r\t"},
        {"^\\[a\\+b\\]\\.\\\\$", "[a+b].\\", "[a+b]x\\"},
        {"a.b", "😀a界b", "a\nb"},
        {"aa\\d$", "aaa1", "aa"},
        {"^(ab?)*$", "", "b"},
        {"^$", "", "x"},
        {"cat|dog", "hotdog", "dollars"},
        {"^x{0}y{0,0}z$", "z", "xyz"},
        {"^a{0,}b{2,}$", "bbb", "ab"},
        {"^(ab|[xy]🍐){2,3}$", "x🍐abab", "abababab"},
        {"^(?:a{2,3}b){2}$", "aabaaab", "aabab"},
        {"^(a?){2}b$", "b", "aaab"},
        {"\\bpear\\b", "épear🍐", "_pear2"},
        {"\\Bcat\\B", "scatter", "cat!"},
        {"(?i)^[a-z]+[^A-Z]$", "Pear!", "PEAR"},
        {"(?i)^éabc$", "éAbC", "ÉABC"},
        {"^(?i:pear)(?-i:X)$", "PEARX", "PEARx"},
        {"^(?i:a(?-i)b)c$", "Abc", "ABC"},
        {"(?mi)^item$", "a\nItEm\nb", "a\nitem\r\nb"},
        {"(?is-m)^a.b$", "A\nB", "A\nB\n"},
        {"^(?s:.).$", "\na", "\n\n"},
        {"^\\p{Letter}+[\\p{Nd}_]\\P{L}$", "élan中٣🍐", "élan3a"},
        {"^[\\P{N}]+$", "x🍐", "x٢"},
        {"(?<=🍐[a-z])\\d(?=\\w.)", "🍐a2b中", "🍐a2b"},
        {"(?<!🍐)pear(?!s)", "pear", "🍐pear pears"},
        {"(?i)(?<=ab)c(?=[d-f]G)", "abCeg", "abcxg"},
        {"^(?:(?=ab)a.){2}$", "abab", "abac"},
        {"(?=abcdefghijklmnop)", "abcdefghijklmnop", "abcdefghijklmno"},
    };
    for (size_t i = 0; i < sizeof(rules) / sizeof(*rules); ++i) {
        PearValue *rule = compile_regex(rules[i].pattern);
        CHECK(!pear_is_copyable(rule));
        CHECK(pear_as_bool(c, B("std.regex.is_match", rule, S(rules[i].yes))));
        CHECK(!pear_as_bool(c, B("std.regex.is_match", rule, S(rules[i].no))));
    }
    CHECK(pear_as_bool(c, B("std.regex.is_match", compile_regex(""), S("any"))));
    PearValue *nul = O(pear_string("a\0b", 3));
    PearValue *binary = O(pear_result_take(c, B("std.regex.compile", nul)));
    CHECK(pear_as_bool(c, B("std.regex.is_match", binary, O(pear_string("xxa\0b", 5)))));
    CHECK(!pear_as_bool(c, B("std.regex.is_match", binary, S("a"))));

    const char *invalid[] = {"(", "(x", "x)", "()", "a|", "|b", "[]", "[", "[^]", "[z-a]", "[a-\\s]",
        "[\\x]", "[[a]]", "\\", "\\p{BadProperty}", "(a)\\1", "*a", "a??", "a++", "^*", "$+",
        "\\pL", "\\P{L", "\\p{}", "[\\p{L}-z]", "[a-\\P{Nd}]", "[\\b]", "\\b{2}",
        "a{}", "a{,3}", "a{1", "a{3,2}", "a{2,x}", "a{2}?", "a{1,,}", "a{99999999999999999999999}",
        "a{513}", "a{512,}", "a{0,257}", "(ab){200}", "(?:x{128}){5}", "(?i)*", "(?x)", "(?ii)",
        "(?i-)", "(?-:x)", "(?:)", "(?<name>x)", "(?=)", "(?=a+)", "(?=a|b)", "(?=^a)",
        "(?=(a))", "(?<!a{1})", "(?<=a", "(?=a)*", "(?=abcdefghijklmnopq)"};
    for (size_t i = 0; i < sizeof(invalid) / sizeof(*invalid); ++i) {
        PearValue *result = B("std.regex.compile", S(invalid[i]));
        err(result);
        CHECK(!strcmp(result->as.result.value->as.object.name, "std.regex.RegexError"));
        CHECK(pear_length(c, pear_field(c, pear_result_value(c, result), "message")) > 0);
    }
    char large[4098]; memset(large, 'a', sizeof(large));
    large[4097] = 0;
    err(B("std.regex.compile", S(large)));
    large[513] = 0;
    err(B("std.regex.compile", S(large)));
    large[512] = 0;
    CHECK(pear_as_bool(c, B("std.regex.is_match", compile_regex(large), S(large))));
    PearValue *exact = compile_regex("a{512}");
    CHECK(pear_as_bool(c, B("std.regex.is_match", exact, S(large))));
    CHECK(!pear_as_bool(c, B("std.regex.is_match", exact, S(large + 1))));
    memset(large, '(', 32); large[32] = 'a'; memset(large + 33, ')', 32); large[65] = 0;
    CHECK(pear_as_bool(c, B("std.regex.is_match", compile_regex(large), S("a"))));
    large[32] = '(';
    err(B("std.regex.compile", S(large)));

    size_t n = 131072;
    char *long_input = malloc(n + 1); CHECK(long_input);
    memset(long_input, 'a', n); long_input[n] = '!';
    PearValue *run = O(pear_string(long_input, n + 1));
    CHECK(!pear_as_bool(c, B("std.regex.is_match", compile_regex("^(a+)+$"), run)));
    CHECK(!pear_as_bool(c, B("std.regex.is_match", compile_regex("((a|aa)?)*b"), run)));
    CHECK(!pear_as_bool(c, B("std.regex.is_match", compile_regex("^(?:a{0,3}){2,}b$"), run)));
    memcpy(long_input + 65534, "pear42", 6);
    CHECK(pear_as_bool(c, B("std.regex.is_match", compile_regex("pear\\d+"), O(pear_string(long_input, n)))));
    free(long_input);

    /* Unpadded buffers put the last legal starting position against ASan's
       red zone. Exercise every vector lane and all scalar tail lengths. */
    const char *patterns[] = {"z", "pe", "aaaXaaa", "item-\\d+", "(pe){2}", "id-(?i:test)", "(?i)item"};
    const char *needles[] = {"z", "pe", "aaaXaaa", "item-7", "pepe", "id-Test", "ItEM"};
    for (size_t i = 0; i < sizeof(patterns) / sizeof(*patterns); ++i) {
        const Regex *rule = compile_regex(patterns[i])->as.resource->regex;
        size_t length = strlen(needles[i]);
        for (size_t size = 0; size <= 70; ++size) {
            unsigned char *s = malloc(size ? size : 1); CHECK(s);
            memset(s, 'a', size);
            CHECK(!rx_search(c, rule, s, size, 0) && !rx_search(c, rule, s, size, 1));
            for (size_t offset = 0; offset + length <= size; ++offset) {
                memcpy(s + offset, needles[i], length);
                CHECK(rx_search(c, rule, s, size, 0) && rx_search(c, rule, s, size, 1));
                memset(s + offset, 'a', length);
            }
            free(s);
        }
    }
    PearValue *invalid_args[] = {S("no regex"), S("text")};
    CHECK(!pear_builtin(c, "std.regex.is_match", 2, invalid_args)); clear_error();
    CHECK(!pear_builtin(c, "std.regex.compile", 0, NULL)); clear_error();
    PearValue *valid = S("abc"), *bad = S("["), *args[] = {binary, nul};
    for (long failure = 0; failure < 16; ++failure) {
        for (int choice = 0; choice < 3; ++choice) {
            fail_allocation = failure;
            PearValue *value = choice == 2 ? pear_builtin(c, "std.regex.is_match", 2, args) :
                pear_builtin(c, "std.regex.compile", 1, choice == 0 ? &valid : &bad);
            fail_allocation = -1;
            CHECK(pear_context_failed(c) ? !value : value != NULL);
            pear_drop(c, value); c->error[0] = 0;
        }
    }
    finish();
}
static void capture_matches(void) {
    start();
    PearValue *rule = compile_regex("item-(\\p{Letter}{2,4})([0-9]+)?(?=!)");
    const PearValue *groups = ok(B("std.regex.captures", rule, S("🍐item-Δé42!")));
    CHECK(pear_length(c, groups) == 3);
    text(pear_field(c, pear_index(c, groups, N(0)), "text"), "item-Δé42");
    const PearValue *first = pear_index(c, groups, N(1));
    text(pear_field(c, first, "text"), "Δé");
    CHECK(pear_as_nat(c, pear_field(c, first, "begin")) == 6);
    CHECK(pear_as_nat(c, pear_field(c, first, "end")) == 8);
    text(pear_field(c, pear_index(c, groups, N(2)), "text"), "42");
    CHECK(!pear_length(c, ok(B("std.regex.captures", rule, S("item-42!")))));
    groups = ok(B("std.regex.captures", rule, S("item-ab!")));
    CHECK(!pear_as_bool(c, pear_field(c, pear_index(c, groups, N(2)), "matched")));
    groups = ok(B("std.regex.captures", compile_regex("(a|ab)(b*)(c*)"), S("xxabbb")));
    text(pear_field(c, pear_index(c, groups, N(1)), "text"), "a");
    text(pear_field(c, pear_index(c, groups, N(2)), "text"), "bbb");
    CHECK(pear_as_bool(c, pear_field(c, pear_index(c, groups, N(3)), "matched")));
    text(pear_field(c, pear_index(c, groups, N(3)), "text"), "");
    groups = ok(B("std.regex.captures", compile_regex("(a.){2}"), S("a1a2")));
    text(pear_field(c, pear_index(c, groups, N(1)), "text"), "a2");
    groups = ok(B("std.regex.captures", compile_regex("(a?|b)*"), S("b")));
    text(pear_field(c, pear_index(c, groups, N(0)), "text"), "");
    const PearValue *empty = pear_index(c, groups, N(1));
    CHECK(pear_as_bool(c, pear_field(c, empty, "matched")));
    text(pear_field(c, empty, "text"), "");
    groups = ok(B("std.regex.captures", compile_regex("(a?)*"), S("aaa")));
    text(pear_field(c, pear_index(c, groups, N(1)), "text"), "a");
    groups = ok(B("std.regex.captures", compile_regex(""), S("any")));
    CHECK(pear_length(c, groups) == 1);
    text(pear_field(c, pear_index(c, groups, N(0)), "text"), "");
    err(B("std.regex.captures", compile_regex("(a)(a)(a)(a)(a)(a)(a)(a)(a)(a)(a)(a)(a)(a)(a)(a)(a)"), S("")));
    size_t n = 524288;
    char *input = malloc(n); CHECK(input); memset(input, 'a', n);
    PearValue *big = O(pear_string(input, n)); free(input);
    err(B("std.regex.captures", compile_regex("((((((((((((((((a+))))))))))))))))"), big));
    CHECK(!pear_length(c, ok(B("std.regex.captures", rule, big))));
    CHECK(!pear_length(c, ok(B("std.regex.captures", compile_regex("^(a|aa)+b$"), big))));
    PearValue *args[] = {rule, S("item-pear42!")};
    for (long failure = 0; failure < 52; ++failure) {
        fail_allocation = failure;
        PearValue *result = pear_builtin(c, "std.regex.captures", 2, args);
        fail_allocation = -1;
        CHECK(pear_context_failed(c) ? !result : result && pear_result_is_ok(c, result));
        pear_drop(c, result); c->error[0] = 0;
    }
    finish();
}
static void process_values(void) {
    start();
    PearValue *empty = O(pear_sequence(c, PEAR_LIST, 0, NULL));
    PearValue *args = O(pear_sequence(c, PEAR_LIST, 4, (PearValue *[]){S("%s:%s:%s"), S("a b"), S(""), S("$HOME;*")}));
    const PearValue *output = ok(B("std.process.run", S("printf"), args, N(5000)));
    text(pear_field(c, output, "stdout"), "a b::$HOME;*");
    text(pear_field(c, output, "stderr"), "");
    CHECK(integer(pear_field(c, output, "exit_code")) == 0);
    output = ok(B("std.process.run", S("cat"), empty, N(5000)));
    text(pear_field(c, output, "stdout"), "");

    PearValue *shell = S("/bin/sh"), *limit = N(5000);
    PearValue *command = O(pear_sequence(c, PEAR_LIST, 2, (PearValue *[]){
        S("-c"), S("dd if=/dev/zero bs=8192 count=16 >&2 2>/dev/null; printf '🍐'; exit 7")}));
    output = ok(B("std.process.run", shell, command, limit));
    CHECK(integer(pear_field(c, output, "exit_code")) == 7);
    text(pear_field(c, output, "stdout"), "🍐");
    CHECK(pear_length(c, pear_field(c, output, "stderr")) == 131072);

    /* Force pipe to reuse stdin and stdout. The child must get its own
       streams, not the saved descriptors or the parent's ignored SIGPIPE. */
    int saved_in = dup(STDIN_FILENO), saved_out = fcntl(STDOUT_FILENO, F_DUPFD, 32);
    CHECK(saved_in >= 0 && saved_out >= 0);
    char probe[128];
    snprintf(probe, sizeof(probe), "test -e /dev/fd/%d && exit 1; printf ok; kill -PIPE $$", saved_out);
    args = O(pear_sequence(c, PEAR_LIST, 2, (PearValue *[]){S("-c"), S(probe)}));
    CHECK(!close(STDIN_FILENO) && !close(STDOUT_FILENO));
    output = ok(B("std.process.run", shell, args, limit));
    CHECK(dup2(saved_in, STDIN_FILENO) == STDIN_FILENO && dup2(saved_out, STDOUT_FILENO) == STDOUT_FILENO);
    close(saved_in); close(saved_out);
    text(pear_field(c, output, "stdout"), "ok");
    CHECK(integer(pear_field(c, output, "exit_code")) == -SIGPIPE);

    PearValue *invalid = O(pear_sequence(c, PEAR_LIST, 1, (PearValue *[]){O(pear_string("a\0b", 3))}));
    err(B("std.process.run", S("printf"), invalid, limit));
    err(B("std.process.run", S(""), empty, limit));
    err(B("std.process.run", S("/no/such/pear-program"), empty, limit));
    err(B("std.process.run", S("true"), empty, N(0)));
    const struct { const char *script, *error; unsigned timeout; } failures[] = {
        {"printf '\\377' >&2", "process output is not UTF-8", 5000},
        {"dd if=/dev/zero bs=8192 count=1024 2>/dev/null; printf x", "process output exceeds 8 MiB", 5000},
        {"exec sleep 5", "process timed out", 30},
        {"exec 1>&- 2>&-; exec sleep 5", "process timed out", 30},
    };
    for (size_t i = 0; i < sizeof(failures) / sizeof(*failures); ++i) {
        args = O(pear_sequence(c, PEAR_LIST, 2, (PearValue *[]){S("-c"), S(failures[i].script)}));
        PearValue *result = B("std.process.run", shell, args, N(failures[i].timeout));
        err(result);
        text(pear_field(c, pear_result_value(c, result), "message"), failures[i].error);
    }
    args = O(pear_sequence(c, PEAR_LIST, 2, (PearValue *[]){S("-c"), S("printf A; printf B >&2")}));
    PearValue *call[] = {shell, args, limit};
    for (long failure = 0; failure < 22; ++failure) {
        fail_allocation = failure;
        PearValue *result = pear_builtin(c, "std.process.run", 3, call);
        fail_allocation = -1;
        CHECK(pear_context_failed(c) ? !result : result && pear_result_is_ok(c, result));
        pear_drop(c, result); c->error[0] = 0;
    }
    finish();
}
static void program_arguments(void) {
    char input[] = "first";
    const char *args[] = {input, ""};
    c = pear_context_new_with_args(2, args); CHECK(c); f = pear_frame_new(c); CHECK(f); ++cases;
    input[0] = 'F';
    PearContext *other = pear_context_new_with_args(0, NULL); CHECK(other);
    PearValue *empty = pear_builtin(other, "pear.runtime.cli.args", 0, NULL);
    CHECK(empty && !pear_length(other, empty) && !pear_context_failed(other));
    text(pear_index(c, B("pear.runtime.cli.args"), N(0)), "first");
    pear_drop(other, empty); pear_context_free(other);
    finish();

    const char *invalid[] = {"good", "\xff"};
    c = pear_context_new_with_args(2, invalid);
    CHECK(c && pear_context_failed(c) && strstr(pear_context_error(c), "UTF-8"));
    pear_context_free(c); c = NULL;
    for (long index = 0; index < 10; ++index) {
        fail_allocation = index;
        PearContext *context = pear_context_new_with_args(2, args);
        int failed = fail_allocation == -1;
        fail_allocation = -1;
        CHECK((!context || pear_context_failed(context)) == failed);
        pear_context_free(context);
    }
}
static void bytes_hex(const PearValue *v, const char *expected) {
    CHECK(pear_tag(v) == PEAR_BYTES && strlen(expected) == pear_length(c, v) * 2);
    for (size_t i = 0; i < pear_length(c, v); ++i) {
        PearValue *index = pear_nat(i); unsigned n = (unsigned)pear_as_nat(c, pear_index(c, v, index)); pear_drop(c, index);
        CHECK(n == (unsigned)(hex_digit((unsigned char)expected[2 * i]) * 16 + hex_digit((unsigned char)expected[2 * i + 1])));
    }
}
static void scalars(void) {
    start();
    CHECK(pear_tag(NULL) == PEAR_UNIT && !pear_context_failed(NULL));
    CHECK(!strcmp(pear_context_error(NULL), "missing context")); pear_fail(NULL, "no context");
    CHECK(pear_as_bool(c, O(pear_bool(55))) == 1);
    CHECK(pear_as_nat(c, I(7)) == 7 && integer(N(8)) == 8);
    CHECK(pear_as_float(c, I(7)) == 7 && pear_as_float(c, N(8)) == 8);
    CHECK(pear_as_float(c, O(pear_float(3.5))) == 3.5);
    PearValue *s = O(pear_string("a\xc3\xa9\xf0\x9f\x8d\x90", 7));
    CHECK(pear_length(c, s) == 3);
    text(pear_index(c, s, N(1)), "\xc3\xa9");
    text(pear_index(c, s, I(2)), "\xf0\x9f\x8d\x90");
    text(s, "a\xc3\xa9\xf0\x9f\x8d\x90");
    CHECK(!pear_string("\xc0\x80", 2));
    CHECK(!pear_string("\xed\xa0\x80", 3));
    CHECK(!pear_string("\xf4\x90\x80\x80", 4));
    CHECK(!pear_string("\xe0\x80\x80", 3));
    CHECK(!pear_string("\xf0\x80\x80\x80", 4));
    CHECK(!pear_string("\xe2", 1));
    CHECK(!pear_string("\xe2xx", 3));
    CHECK(!pear_string(NULL, 1));
    bytes_hex(O(pear_bytes((const uint8_t *)"\x00\xff", 2)), "00ff");
    CHECK(pear_equal(I(-1), I(-1)) && !pear_equal(I(-1), N(UINT64_MAX)));
    CHECK(pear_equal(N(UINT64_MAX), N(UINT64_MAX)));
    CHECK(!pear_equal(O(pear_float(NAN)), O(pear_float(NAN))));
    CHECK(pear_as_bool(c, O(pear_binary(c, "<", N(UINT64_MAX), O(pear_float(0x1p64))))));
    CHECK(pear_as_bool(c, O(pear_binary(c, ">", O(pear_float(0x1p63)), I(INT64_MAX)))));
    CHECK(pear_equal(I(INT64_MIN), O(pear_float(-0x1p63))));
    CHECK(!pear_equal(I(INT64_MIN + 1), O(pear_float(-0x1p63))));
    CHECK(!pear_equal(N(UINT64_C(9007199254740993)), O(pear_float(0x1p53))));
    CHECK(pear_as_bool(c, O(pear_binary(c, "<", O(pear_float(-1.5)), I(-1)))));
    CHECK(pear_as_bool(c, O(pear_binary(c, "<", N(1), O(pear_float(1.5))))));
    CHECK(pear_equal(O(pear_unit()), O(pear_unit())) && pear_equal(NULL, NULL));
    CHECK(!pear_equal(NULL, I(0)) && !pear_equal(S("0"), I(0)));
    CHECK(pear_equal(S("abc"), S("abc")) && !pear_equal(S("a"), S("b")));
    CHECK(pear_equal(O(pear_bool(1)), O(pear_bool(1))));
    CHECK(pear_frame_track(f, s) == s);
    CHECK(pear_frame_take(NULL, s) == s);
    PearValue *detached = O(pear_int(99));
    CHECK(pear_frame_take(f, detached) == detached); pear_drop(c, detached);
    size_t capacity = f->capacity;
    for (size_t i = 0; i < 10000; ++i) {
        PearValue *temporary = O(pear_unit());
        pear_drop(c, pear_frame_take(f, temporary));
    }
    CHECK(f->capacity == capacity);
    pear_frame_free(NULL); pear_drop(c, NULL);
    CHECK(pear_frame_track(NULL, NULL) == NULL);
    CHECK(!pear_as_bool(c, I(1))); clear_error();
    CHECK(!pear_as_nat(c, I(-1))); clear_error();
    CHECK(!integer(N(UINT64_MAX))); clear_error();
    CHECK(!pear_as_float(c, S("x"))); clear_error();
    size_t n = 12; CHECK(!strcmp(pear_as_string(c, I(1), &n), "") && n == 0); clear_error();
    CHECK(!pear_length(c, O(pear_unit()))); clear_error();
    CHECK(!pear_clone(c, NULL)); clear_error();
    CHECK(!pear_index(c, NULL, I(0))); clear_error();
    CHECK(!pear_index(c, I(1), I(0))); clear_error();
    CHECK(!pear_index(c, s, N(3))); clear_error();
    CHECK(!pear_index(c, s, I(-1))); clear_error();
    pear_fail(c, "first"); pear_fail(c, "second"); CHECK(!strcmp(pear_context_error(c), "first")); clear_error();
    finish();
}
static void arithmetic(void) {
    start();
    const char *ops[] = {"+", "-", "*", "/", "%", "**"};
    int64_t expected[] = {11, 5, 24, 2, 2, 512};
    for (size_t i = 0; i < 6; ++i) {
        CHECK(integer(O(pear_binary(c, ops[i], I(8), I(3)))) == expected[i]);
        CHECK(pear_as_nat(c, O(pear_binary(c, ops[i], N(8), N(3)))) == (uint64_t)expected[i]);
        double value = pear_as_float(c, O(pear_binary(c, ops[i], O(pear_float(8)), I(3))));
        CHECK(fabs(value - (i == 3 ? 8.0 / 3 : expected[i])) < 1e-10);
    }
    const char *comparisons[] = {"<", "<=", ">", ">=", "==", "!="};
    for (size_t i = 0; i < 6; ++i) CHECK(pear_as_bool(c, O(pear_binary(c, comparisons[i], I(2), I(3)))) == (i == 0 || i == 1 || i == 5));
    CHECK(pear_as_bool(c, O(pear_binary(c, "<", S("a"), S("aa")))));
    CHECK(pear_as_bool(c, O(pear_binary(c, ">", S("b"), S("a")))));
    CHECK(pear_as_bool(c, O(pear_binary(c, ">", N(1), I(-1)))));
    CHECK(pear_as_bool(c, O(pear_binary(c, ">=", O(pear_float(1)), N(1)))));
    CHECK(!pear_as_bool(c, O(pear_binary(c, "and", O(pear_bool(1)), O(pear_bool(0))))));
    CHECK(pear_as_bool(c, O(pear_binary(c, "or", O(pear_bool(0)), O(pear_bool(1))))));
    CHECK(pear_as_bool(c, O(pear_binary(c, "implies", O(pear_bool(0)), O(pear_bool(0))))));
    text(O(pear_binary(c, "+", S("green "), S("pear"))), "green pear");
    CHECK(integer(O(pear_unary(c, "-", I(9)))) == -9);
    CHECK(integer(O(pear_unary(c, "-", N((uint64_t)INT64_MAX + 1)))) == INT64_MIN);
    CHECK(integer(O(pear_unary(c, "-", N(9)))) == -9);
    CHECK(pear_as_float(c, O(pear_unary(c, "-", O(pear_float(1.5))))) == -1.5);
    CHECK(integer(O(pear_unary(c, "+", I(9)))) == 9);
    CHECK(pear_as_bool(c, O(pear_unary(c, "not", O(pear_bool(0))))));
    CHECK(pear_as_bool(c, O(pear_unary(c, "!", O(pear_bool(0))))));
    for (size_t i = 0; i < 3; ++i) {
        CHECK(!pear_binary(c, ops[i], I(i == 1 ? INT64_MIN : INT64_MAX), I(i == 2 ? 2 : 1))); clear_error();
    }
    CHECK(!pear_binary(c, "+", N(UINT64_MAX), N(1))); clear_error();
    CHECK(!pear_binary(c, "-", N(0), N(1))); clear_error();
    CHECK(!pear_binary(c, "*", N(UINT64_MAX), N(2))); clear_error();
    CHECK(!pear_binary(c, "**", I(2), I(63))); clear_error();
    CHECK(!pear_binary(c, "**", N(2), N(64))); clear_error();
    CHECK(!pear_binary(c, "**", I(2), I(-1))); clear_error();
    CHECK(!pear_binary(c, "/", I(INT64_MIN), I(-1))); clear_error();
    CHECK(!pear_binary(c, "%", I(INT64_MIN), I(-1))); clear_error();
    CHECK(!pear_binary(c, "/", I(1), I(0))); clear_error();
    CHECK(!pear_binary(c, "/", N(1), N(0))); clear_error();
    CHECK(!pear_binary(c, "/", O(pear_float(1)), I(0))); clear_error();
    CHECK(!pear_binary(c, "**", O(pear_float(-1)), O(pear_float(.5)))); clear_error();
    CHECK(!pear_binary(c, "*", O(pear_float(DBL_MAX)), O(pear_float(2)))); clear_error();
    CHECK(!pear_binary(c, "+", N(UINT64_MAX), I(1))); clear_error();
    CHECK(!pear_unary(c, "-", I(INT64_MIN))); clear_error();
    CHECK(!pear_unary(c, "-", N(UINT64_MAX))); clear_error();
    CHECK(!pear_unary(c, "?", I(1))); clear_error();
    CHECK(!pear_binary(c, "?", I(1), I(2))); clear_error();
    CHECK(!pear_binary(c, "?", N(1), N(2))); clear_error();
    CHECK(!pear_binary(c, "+", S("x"), I(2))); clear_error();
    CHECK(!pear_binary(c, "<", S("x"), I(2))); clear_error();
    CHECK(!pear_binary(c, "<", O(pear_float(NAN)), I(2))); clear_error();
    CHECK(!pear_binary(c, "in", I(1), I(2))); clear_error();
    finish();
}
static unsigned destructors;
static void destructor(PearContext *context, PearValue *object) {
    CHECK(pear_field(context, object, "nested")); ++destructors;
}
static PearValue *object(PearContext *context, PearValue *value) {
    const char *names[] = {"nested"}; return pear_object(context, "Box", 1, names, &value, destructor);
}
static void packed_values(void) {
    start();
    PearValue *base = O(pear_bytes((const uint8_t *)"a\xc3\xa9z", 4));
    PearValue *window = O(pear_result_take(c, B("std.data.slice_bytes", base, N(1), N(2))));
    CHECK(window->as.text.bytes == base->as.text.bytes + 1);
    PearValue *retained = O(pear_clone(c, window));
    pear_drop(c, pear_frame_take(f, base));
    pear_drop(c, pear_frame_take(f, window));
    text(ok(B("std.data.text", retained)), "\xc3\xa9");
    err(B("std.data.slice_bytes", retained, N(1), N(UINT64_MAX)));
    CHECK(pear_length(c, ok(B("std.data.slice_bytes", retained, N(2), N(0)))) == 0);
    PearValue *items = B("std.data.packed_ints");
    CHECK(!pear_is_copyable(items));
    for (int i = 0; i < 600; ++i) {
        PearValue *number = pear_int(i);
        pear_drop(c, pear_builtin(c, "std.data.packed_ints_push", 2, (PearValue *[]){items, number}));
        pear_drop(c, number);
    }
    CHECK(integer(B("std.data.packed_ints_size", items)) == 600);
    PearValue *copy = O(pear_result_take(c, B("std.data.packed_ints_slice", items, N(253), N(300))));
    Packed *src = items->as.resource->state, *dst = copy->as.resource->state;
    CHECK(src->pages[1] == dst->pages[1]);
    ok(B("std.data.packed_ints_set", copy, N(3), I(INT64_MIN)));
    CHECK(src->pages[0] == dst->pages[0] && src->pages[1] != dst->pages[1]);
    CHECK(integer(ok(B("std.data.packed_ints_get", items, N(256)))) == 256);
    CHECK(integer(ok(B("std.data.packed_ints_get", copy, N(3)))) == INT64_MIN);
    B("std.data.packed_ints_push", copy, I(-9));
    CHECK(integer(ok(B("std.data.packed_ints_get", items, N(553)))) == 553);
    PearValue *nested = O(pear_result_take(c, B("std.data.packed_ints_slice", copy, N(299), N(2))));
    pear_drop(c, pear_frame_take(f, copy));
    CHECK(integer(ok(B("std.data.packed_ints_get", nested, N(1)))) == -9);
    err(B("std.data.packed_ints_set", nested, N(2), I(0)));
    err(B("std.data.packed_ints_slice", nested, N(1), N(UINT64_MAX)));
    PearValue *nats = B("std.data.packed_nats");
    B("std.data.packed_nats_push", nats, N(UINT64_MAX));
    CHECK(pear_as_nat(c, ok(B("std.data.packed_nats_get", nats, N(0)))) == UINT64_MAX);
    PearValue *zero = N(0), *one = N(1);
    for (long failure = 0; failure < 6; ++failure) {
        fail_allocation = failure;
        PearValue *value = pear_builtin(c, "std.data.packed_nats_slice", 3, (PearValue *[]){nats, zero, one});
        fail_allocation = -1;
        if (!value) clear_error();
        pear_drop(c, value);
    }
    pear_freeze(nats);
    CHECK(!B("std.data.packed_nats_set", nats, zero, one)); clear_error();
    finish();
}
static void containers(void) {
    packed_values();
    start(); destructors = 0;
    PearValue *items[] = {I(2), I(1), I(2)};
    PearValue *list = O(pear_sequence(c, PEAR_LIST, 3, items));
    PearValue *tuple = O(pear_sequence(c, PEAR_TUPLE, 3, items));
    PearValue *set = O(pear_sequence(c, PEAR_SET, 3, items));
    CHECK(pear_length(c, list) == 3 && pear_length(c, set) == 2);
    CHECK(integer(pear_index(c, tuple, I(1))) == 1);
    CHECK(pear_equal(list, O(pear_clone(c, list))) && pear_equal(tuple, O(pear_clone(c, tuple))));
    PearValue *different = O(pear_sequence(c, PEAR_LIST, 2, items));
    CHECK(!pear_equal(list, different)); pear_set_index(c, different, I(0), I(5));
    CHECK(!pear_equal(different, O(pear_sequence(c, PEAR_LIST, 2, items))));
    PearValue *reverse[] = {I(1), I(2)};
    CHECK(pear_equal(set, O(pear_sequence(c, PEAR_SET, 2, reverse))));
    CHECK(!pear_equal(set, O(pear_sequence(c, PEAR_SET, 1, reverse))));
    PearValue *other[] = {I(2), I(3)};
    CHECK(!pear_equal(set, O(pear_sequence(c, PEAR_SET, 2, other))));
    pear_set_index(c, set, I(1), I(2)); clear_error();
    pear_set_index(c, set, I(1), I(3)); CHECK(integer(pear_index(c, set, I(1))) == 3);
    PearValue *keys[] = {S("a"), S("b"), S("a")};
    PearValue *map = O(pear_map(c, 3, keys, items));
    CHECK(pear_length(c, map) == 2 && integer(pear_index(c, map, S("b"))) == 1);
    CHECK(pear_equal(map, O(pear_clone(c, map))));
    PearValue *map2 = O(pear_map(c, 1, keys, items)); CHECK(!pear_equal(map, map2));
    pear_set_index(c, map2, S("b"), I(99)); CHECK(!pear_equal(map, map2));
    pear_set_index(c, map2, S("a"), I(2)); pear_set_index(c, map2, S("b"), I(1)); CHECK(pear_equal(map, map2));
    pear_set_index(c, map2, S("c"), I(3)); CHECK(pear_length(c, map2) == 3);
    CHECK(pear_as_bool(c, O(pear_binary(c, "in", S("c"), map2))));
    CHECK(!pear_as_bool(c, O(pear_binary(c, "in", S("z"), map2))));
    CHECK(pear_as_bool(c, O(pear_binary(c, "in", I(1), list))));
    CHECK(!pear_as_bool(c, O(pear_binary(c, "in", I(7), list))));
    CHECK(!pear_index(c, map, S("missing"))); clear_error();
    PearValue *box = O(object(c, list));
    text(S(pear_class_name(c, box)), "Box");
    pear_freeze(box);
    PearValue *copy = O(pear_with(c, box, 0, NULL, NULL));
    CHECK(pear_equal(box, copy));
    PearValue *nested = (PearValue *)pear_field(c, copy, "nested");
    pear_set_index(c, nested, I(0), I(10));
    CHECK(integer(pear_index(c, pear_field(c, box, "nested"), I(0))) == 2);
    CHECK(!pear_equal(box, copy));
    pear_set_index(c, (PearValue *)pear_field(c, box, "nested"), I(0), I(10)); clear_error();
    pear_set_field(c, box, "nested", I(4)); clear_error();
    pear_set_field(c, copy, "nested", I(4)); CHECK(integer(pear_field(c, copy, "nested")) == 4);
    pear_set_field(c, copy, "missing", I(4)); clear_error();
    CHECK(!pear_field(c, copy, "missing")); clear_error();
    CHECK(!pear_field(c, I(1), "x")); clear_error();
    CHECK(!strcmp(pear_class_name(c, I(1)), "")); clear_error();
    const char *names[] = {"nested"};
    PearValue *change[] = {I(6)};
    PearValue *third = O(pear_with(c, box, 1, names, change)); CHECK(integer(pear_field(c, third, "nested")) == 6);
    PearValue *assigned = O(pear_int(3)); PearValue *same = assigned;
    pear_assign_owned(c, assigned, pear_with(c, third, 0, NULL, NULL)); CHECK(assigned == same && pear_equal(assigned, third));
    pear_assign_owned(c, assigned, assigned); CHECK(pear_equal(assigned, third));
    pear_assign(c, box, I(0)); clear_error();
    CHECK(!pear_sequence(c, PEAR_INT, 0, NULL)); clear_error();
    CHECK(!pear_sequence(c, PEAR_LIST, 1, NULL)); clear_error();
    CHECK(!pear_map(c, 1, NULL, NULL)); clear_error();
    CHECK(!pear_object(c, NULL, 0, NULL, NULL, NULL)); clear_error();
    CHECK(!pear_with(c, I(1), 0, NULL, NULL)); clear_error();
    const char *bad_names[] = {"bad"}; CHECK(!pear_with(c, box, 1, bad_names, change)); clear_error();
    pear_set_index(c, I(1), I(0), I(2)); clear_error();
    pear_set_index(c, list, I(100), I(2)); clear_error();
    pear_set_field(c, I(1), "x", I(2)); clear_error();
    PearValue *result = O(pear_result(1, pear_int(4))), *failure = O(pear_result(0, pear_int(4)));
    CHECK(integer(ok(result)) == 4 && integer(pear_result_value(c, failure)) == 4);
    CHECK(pear_equal(result, O(pear_clone(c, result))) && !pear_equal(result, failure));
    pear_freeze(result); CHECK(O(pear_clone(c, result)));
    CHECK(!pear_result_is_ok(c, I(0))); clear_error();
    CHECK(!pear_result_value(c, I(0))); clear_error();
    finish(); CHECK(destructors == 5);
}
static void globals_and_calls(void) {
    start();
    PearValue *owner = pear_int(5);
    pear_global_set(c, "owner", owner); CHECK(pear_global(c, "owner") == owner);
    pear_global_borrow(c, "alias", owner); CHECK(pear_global(c, "alias") == owner);
    pear_assign(c, owner, I(9)); CHECK(integer(pear_global(c, "alias")) == 9);
    CHECK(!pear_global_take(c, "alias")); clear_error();
    pear_global_borrow(c, "owner", owner); clear_error(); CHECK(pear_global(c, "owner") == owner);
    pear_global_borrow(c, "alias", owner); pear_global_set(c, "alias", pear_int(1));
    pear_global_set(c, "owner", owner); CHECK(integer(pear_global(c, "owner")) == 9);
    PearValue *taken = pear_global_take(c, "owner"); CHECK(taken == owner); pear_drop(c, taken);
    CHECK(!pear_global(c, "owner")); clear_error();
    pear_global_set(c, "owner", pear_int(5)); pear_global_set(c, "owner", pear_int(7));
    pear_global_borrow(c, "alias", pear_global(c, "owner"));
    CHECK(integer(pear_global(c, "alias")) == 7);
    pear_global_borrow(c, "bad", NULL); clear_error();
    pear_register(c, NULL, NULL, ""); clear_error();
    CHECK(!pear_call(c, "missing", 0, NULL)); clear_error();
    CHECK(integer(B("len", S("abc"))) == 3);
    CHECK(integer(ok(B("Ok", I(8)))) == 8);
    CHECK(integer(pear_result_value(c, B("Err", I(8)))) == 8);
    CHECK(!pear_builtin(c, "len", 0, NULL)); clear_error();
    finish();
}
static PearValue *add(PearContext *context, size_t n, PearValue *const *args) {
    CHECK(n == 2); return pear_binary(context, "+", args[0], args[1]);
}
static PearValue *take_identity(PearContext *context, size_t n, PearValue *const *args) {
    (void)context; CHECK(n == 1); return args[0];
}
static atomic_int resolutions;
static PearFunction resolver(PearContext *context, const char *name, void *data) {
    CHECK(data == &resolutions); atomic_fetch_add(&resolutions, 1);
    if (!strcmp(name, "lazy")) { pear_register(context, name, add, "rr"); return add; }
    return NULL;
}
static void calls(void) {
    start(); atomic_store(&resolutions, 0);
    pear_register(c, "lazy", NULL, "rr");
    pear_set_resolver(c, resolver, &resolutions);
    PearValue *args[] = {I(2), I(3)};
    CHECK(integer(O(pear_call(c, "lazy", 2, args))) == 5);
    CHECK(integer(O(pear_call(c, "lazy", 2, args))) == 5 && atomic_load(&resolutions) == 1);
    CHECK(!pear_call(c, "lazy", 1, args)); clear_error();
    pear_set_resolver(c, NULL, NULL);
    PearValue *captures[] = {pear_int(10)};
    PearValue *closure = O(pear_function(c, "lazy", 1, captures));
    PearValue *explicit[] = {I(5)};
    CHECK(integer(O(pear_invoke(c, closure, 1, explicit))) == 15);
    PearValue *clone = O(pear_clone(c, closure)); pear_freeze(closure);
    CHECK(integer(O(pear_invoke(c, clone, 1, explicit))) == 15);
    CHECK(!pear_equal(closure, clone) && pear_equal(closure, closure));
    CHECK(!pear_invoke(c, I(0), 0, NULL)); clear_error();
    pear_register(c, "take", take_identity, "t");
    PearValue *owned = pear_int(4); CHECK(pear_call(c, "take", 1, &owned) == owned); pear_drop(c, owned);
    owned = pear_int(5); pear_fail(c, "caller already failed"); CHECK(!pear_call(c, "take", 1, &owned)); clear_error();
    finish();
}
static int equal_scalars(PearScalar a, PearScalar b) {
    return a.tag == b.tag && a.as.natural == b.as.natural;
}
static void unboxed_scalars(void) {
    start();
    PearValue *values[] = {O(pear_unit()), O(pear_bool(1)), I(-4), N(4), O(pear_float(2.5))};
    for (size_t i = 0; i < sizeof(values) / sizeof(*values); ++i) {
        PearScalar raw = pear_unbox(c, values[i]);
        CHECK(raw.tag == (int32_t)pear_tag(values[i]) && pear_equal(O(pear_box(raw)), values[i]));
        CHECK(pear_is_scalar(values[i], raw) && equal_scalars(pear_unbox_owned(c, pear_clone(c, values[i])), raw));
    }
    CHECK(!pear_is_scalar(I(1), pear_no_scalar()) && !pear_is_scalar(NULL, pear_scalar_int(1)));
    CHECK(!pear_box(pear_no_scalar()) && !pear_box(pear_omitted()));
    CHECK(pear_unbox(c, S("x")).tag == PEAR_NO_SCALAR); clear_error();
    CHECK(pear_unbox_owned(c, pear_string("x", 1)).tag == PEAR_NO_SCALAR); clear_error();
    PearValue *frozen = I(3); pear_freeze(frozen);
    CHECK(pear_unbox(c, frozen).frozen);

    /* The inline paths, the scalar helper and the boxed operator must agree. */
    PearScalar numbers[] = {
        pear_scalar_int(INT64_MIN), pear_scalar_int(-1), pear_scalar_int(0), pear_scalar_int(3), pear_scalar_int(INT64_MAX),
        pear_scalar_nat(0), pear_scalar_nat(2), pear_scalar_nat((uint64_t)INT64_MAX + 1), pear_scalar_nat(UINT64_MAX),
        pear_scalar_float(-1.5), pear_scalar_float(0), pear_scalar_bool(1), pear_scalar_unit()};
    const char *names[] = {"+", "-", "*", "/", "%", "**", "==", "!=", "<", "<=", ">", ">="};
    PearScalar (*const inlined[])(PearContext *, PearScalar, PearScalar) = {
        pear_scalar_add, pear_scalar_subtract, pear_scalar_multiply, pear_scalar_divide, pear_scalar_remainder, NULL,
        pear_scalar_equal, pear_scalar_not_equal, pear_scalar_less, pear_scalar_less_equal, pear_scalar_greater, pear_scalar_greater_equal};
    size_t total = sizeof(numbers) / sizeof(*numbers);
    for (size_t op = 0; op < 12; ++op) for (size_t i = 0; i < total; ++i) for (size_t j = 0; j < total; ++j) {
        PearScalar outcome[3];
        PearValue *boxed = pear_binary(c, names[op], O(pear_box(numbers[i])), O(pear_box(numbers[j])));
        int failed = pear_context_failed(c);
        CHECK(failed == !boxed);
        if (failed) clear_error();
        outcome[0] = boxed ? pear_unbox_owned(c, boxed) : pear_no_scalar();
        outcome[1] = pear_operate_scalar(c, (PearOperator)op, numbers[i], numbers[j]);
        CHECK(pear_context_failed(c) == failed);
        if (failed) clear_error();
        outcome[2] = inlined[op] ? inlined[op](c, numbers[i], numbers[j]) : outcome[1];
        if (inlined[op] && failed) clear_error();
        CHECK(!pear_context_failed(c));
        CHECK(outcome[0].tag == outcome[1].tag && outcome[1].tag == outcome[2].tag);
        if (!failed) CHECK(equal_scalars(outcome[0], outcome[1]) && equal_scalars(outcome[1], outcome[2]));
    }
    CHECK(pear_operate_scalar(c, PEAR_ADD, pear_no_scalar(), numbers[0]).tag == PEAR_NO_SCALAR); clear_error();
    CHECK(pear_truth(c, pear_scalar_bool(1)) && !pear_truth(c, pear_scalar_bool(0)));
    pear_truth(c, pear_scalar_int(1)); clear_error();
    CHECK(pear_scalar_to_int(c, pear_scalar_nat(5)) == 5 && pear_scalar_to_nat(c, pear_scalar_int(5)) == 5);
    pear_scalar_to_int(c, pear_scalar_nat(UINT64_MAX)); clear_error();
    pear_scalar_to_nat(c, pear_scalar_int(-1)); clear_error();
    CHECK(equal_scalars(pear_scalar_negate(c, pear_scalar_int(4)), pear_scalar_int(-4)));
    CHECK(equal_scalars(pear_negate(c, pear_scalar_nat((uint64_t)INT64_MAX + 1)), pear_scalar_int(INT64_MIN)));
    CHECK(pear_negate(c, pear_scalar_float(1.5)).as.floating == -1.5);
    pear_scalar_negate(c, pear_scalar_int(INT64_MIN)); clear_error();
    pear_negate(c, pear_scalar_nat(UINT64_MAX)); clear_error();
    finish();
}
static void positional_access(void) {
    start();
    PearValue *items[] = {pear_int(4), pear_int(5)};
    PearValue *list = O(pear_sequence_owned(c, PEAR_LIST, 2, items));
    CHECK(integer(pear_index_at(c, list, pear_scalar_nat(1))) == 5 && integer(pear_item(c, list, 0)) == 4);
    pear_set_index_at(c, list, pear_scalar_nat(0), pear_int(6)); CHECK(integer(pear_item(c, list, 0)) == 6);
    CHECK(!pear_index_at(c, list, pear_scalar_int(-1))); clear_error();
    CHECK(!pear_index_at(c, list, pear_no_scalar())); clear_error();
    CHECK(!pear_item(c, list, 2)); clear_error();
    CHECK(!pear_item_key(c, list, 0)); clear_error();
    CHECK(!pear_item(c, I(1), 0)); clear_error();
    CHECK(integer(O(pear_index_take_at(c, list, pear_scalar_nat(1)))) == 5);

    PearValue *keys[] = {pear_string("b", 1), pear_string("a", 1)}, *entries[] = {pear_int(1), pear_int(2)};
    PearValue *map = O(pear_map_owned(c, 2, keys, entries));
    text(pear_item_key(c, map, 0), "b"); CHECK(integer(pear_item(c, map, 1)) == 2);
    CHECK(!pear_item_key(c, map, 2)); clear_error();

    const char *names[] = {"x", "y"};
    PearValue *fields[] = {pear_int(1), pear_int(2)};
    PearValue *object = O(pear_object_owned(c, "Point", 2, names, fields, NULL));
    CHECK(integer(pear_field_at(c, object, 1, "y")) == 2);
    CHECK(integer(pear_field_at(c, object, 0, "y")) == 2 && integer(pear_field_at(c, object, 9, "x")) == 1);
    CHECK(!pear_field_at(c, object, 0, "z")); clear_error();
    CHECK(!pear_field_at(c, list, 0, "x")); clear_error();

    PearScalar coordinates[2];
    CHECK(!pear_unbox_fields(c, object, "Point", 2, (const char *[]){"y", "x"}, coordinates));
    CHECK(!pear_context_failed(c) && equal_scalars(coordinates[0], pear_scalar_int(2)));
    PearValue *swapped = O(pear_box_fields(c, "Point", 2, names, coordinates, 1));
    CHECK(pear_unbox_fields(c, swapped, "Point", 2, names, coordinates));
    CHECK(coordinates[0].frozen && coordinates[1].frozen && equal_scalars(coordinates[1], pear_scalar_int(1)));
    CHECK(!pear_unbox_fields(c, swapped, "Other", 2, names, coordinates)); clear_error();

    PearValue *cell = pear_unit();
    pear_assign(c, cell, object);
    pear_set_field_owned(c, cell, "x", pear_int(9));
    CHECK(integer(pear_field(c, object, "x")) == 1);
    pear_assign_owned(c, object, cell);
    CHECK(integer(pear_field(c, object, "x")) == 9);
    pear_assign(c, object, swapped);
    CHECK(pear_equal(object, swapped));

    PearValue *source = S("aé🍐"); size_t offset = 0;
    CHECK(pear_text_size(c, source) == 7);
    text(O(pear_character(c, source, &offset)), "a"); text(O(pear_character(c, source, &offset)), "é");
    text(O(pear_character(c, source, &offset)), "🍐"); CHECK(offset == 7);
    CHECK(!pear_character(c, source, &offset)); clear_error();
    CHECK(!pear_text_size(c, list)); clear_error();
    PearValue *bytes = B("String.bytes", source);
    CHECK(equal_scalars(pear_byte(c, bytes, 1), pear_scalar_nat(0xc3)));
    CHECK(equal_scalars(pear_byte_at(c, bytes, pear_scalar_int(0)), pear_scalar_nat('a')));
    CHECK(pear_byte(c, bytes, 7).tag == PEAR_NO_SCALAR); clear_error();
    CHECK(pear_byte_at(c, bytes, pear_scalar_int(-1)).tag == PEAR_NO_SCALAR); clear_error();
    CHECK(pear_is_text(source, "aé🍐", 7) && !pear_is_text(source, "a", 1) && !pear_is_text(list, "", 0));

    PearValue *shared = pear_share(c, source); CHECK(shared == source); pear_drop(c, shared);
    CHECK(!pear_share(c, NULL)); clear_error();
    text(source, "aé🍐");
    finish();
}
static PearScalar direct_target(PearContext *context) { (void)context; return pear_scalar_int(9); }
static PearFunction direct_resolver(PearContext *context, const char *name, void *data) {
    (void)context; (void)data;
    PearFunction function = NULL;
    PearScalar (*target)(PearContext *) = direct_target;
    if (!strcmp(name, "$direct:target")) memcpy(&function, &target, sizeof(function));
    return function;
}
static void direct_calls(void) {
    start();
    CHECK(!pear_resolve_direct(c, "target")); clear_error();
    pear_set_resolver(c, direct_resolver, NULL);
    PearScalar (*target)(PearContext *);
    void *address = pear_resolve_direct(c, "target"); CHECK(address);
    memcpy(&target, &address, sizeof(target)); CHECK(target(c).as.integer == 9);
    CHECK(!pear_resolve_direct(c, "absent")); clear_error();
    pear_set_resolver(c, NULL, NULL);
    CHECK(pear_ready(c));
    pear_fail(c, "first"); CHECK(!pear_ready(c) && !strcmp(pear_context_error(c), "first")); clear_error();
    finish();
}
static void strings_data_math(void) {
    start();
    PearValue *source = S("green green pear");
    text(B("String.replace", source, S("green"), S("ripe")), "ripe green pear");
    text(source, "green green pear");
    text(B("string_replace_first", source, S(""), S("a ")), "a green green pear");
    text(B("String.replace", S(""), S(""), S("pear")), "pear");
    text(B("string_replace_first", source, S("missing"), S("x")), "green green pear");
    CHECK(!pear_builtin(c, "String.replace", 2, (PearValue *[]){source, source})); clear_error();
    CHECK(!B("String.replace", I(1), source, source)); clear_error();
    bytes_hex(B("String.bytes", S("abc")), "616263");
    text(ok(B("std.data.text", B("std.data.bytes", S("pear")))), "pear");
    err(B("std.data.text", O(pear_bytes((const uint8_t *)"\xff", 1))));
    PearValue *range = B("std.data.range", I(-2), I(3));
    CHECK(pear_length(c, range) == 5 && integer(pear_index(c, range, I(4))) == 2);
    CHECK(!pear_length(c, B("std.data.range", I(3), I(2))));
    PearValue *items[] = {I(7), I(2), I(2), I(-1)};
    PearValue *list = O(pear_sequence(c, PEAR_LIST, 4, items)), *sorted = B("std.data.sort", list);
    CHECK(integer(pear_index(c, sorted, I(0))) == -1 && integer(pear_index(c, list, I(0))) == 7);
    CHECK(pear_as_bool(c, B("std.data.contains", sorted, I(2))));
    CHECK(!pear_length(c, B("std.data.list")) && !pear_length(c, B("std.data.set")));
    PearValue *map = B("std.data.map");
    B("std.data.put", map, S("one"), I(1)); B("std.data.put", map, S("two"), I(2));
    CHECK(integer(ok(B("std.data.get", map, S("two")))) == 2);
    err(B("std.data.get", map, S("three")));
    CHECK(pear_length(c, B("std.data.keys", map)) == 2);
    CHECK(integer(pear_index(c, B("std.data.values", map), I(1))) == 2);
    PearValue *iterator = B("std.data.iterator", sorted);
    for (int i = 0; i < 4; ++i) CHECK(pear_equal(ok(B("std.data.next", iterator)), pear_index(c, sorted, I(i))));
    err(B("std.data.next", iterator));
    CHECK(!pear_clone(c, iterator)); clear_error();
    pear_freeze(iterator); CHECK(!B("std.data.next", iterator)); clear_error();
    CHECK(integer(B("std.maths.abs", I(-5))) == 5);
    CHECK(integer(B("std.maths.abs", I(5))) == 5);
    CHECK(pear_as_nat(c, B("std.maths.abs", N(5))) == 5);
    CHECK(pear_as_float(c, B("std.maths.abs", O(pear_float(-.5)))) == .5);
    CHECK(integer(B("std.maths.min", I(1), I(2))) == 1);
    CHECK(integer(B("std.maths.max", I(1), I(2))) == 2);
    const char *names[] = {"sqrt", "sin", "cos", "floor", "ceil", "round", "pow"};
    double values[] = {4, 0, 0, 1.2, 1.2, 1.5, 2}, expected[] = {2, 0, 1, 1, 2, 2, 8};
    for (size_t i = 0; i < 7; ++i) {
        char name[48]; snprintf(name, sizeof(name), "std.maths.%s", names[i]);
        PearValue *args[] = {O(pear_float(values[i])), O(pear_float(3))};
        PearValue *result = O(pear_builtin(c, name, i == 6 ? 2 : 1, args));
        CHECK(fabs(pear_as_float(c, ok(result)) - expected[i]) < 1e-12);
    }
    err(B("std.maths.sqrt", O(pear_float(-1)))); err(B("std.maths.pow", O(pear_float(DBL_MAX)), O(pear_float(2))));
    err(B("std.maths.unknown", I(1)));
    CHECK(!B("std.maths.abs", S("x"))); clear_error();
    CHECK(!B("std.maths.min", O(pear_unit()), O(pear_unit()))); clear_error();
    CHECK(!B("std.maths.sqrt", S("x"))); clear_error();
    CHECK(!B("std.data.unknown", I(0))); clear_error();
    PearValue *mixed[] = {I(1), S("a")};
    CHECK(!B("std.data.sort", O(pear_sequence(c, PEAR_LIST, 2, mixed)))); clear_error();
    finish();
}
static void write_fixture(const char *path, const char *data) {
    FILE *file = fopen(path, "wb"); CHECK(file); CHECK(fwrite(data, 1, strlen(data), file) == strlen(data)); CHECK(!fclose(file));
}
static void filesystem_replay(void) {
    start();
    const char *directory = ".groundwork/cache/runtime/fixture";
    PearValue *dir = S(directory), *path = S(".groundwork/cache/runtime/fixture/file.txt");
    ok(B("std.files.mkdir", dir)); err(B("std.files.mkdir", dir));
    ok(B("std.files.write", path, S("hello \xc3\xa9")));
    CHECK(pear_as_bool(c, ok(B("std.files.exists", path))));
    CHECK(!pear_as_bool(c, ok(B("std.files.exists", S(".groundwork/cache/runtime/absent")))));
    text(ok(B("std.files.Files.read", path)), "hello \xc3\xa9");
    CHECK(pear_length(c, ok(B("std.files.list", dir))) == 1);
    err(B("std.files.list", path)); err(B("std.files.read", S(".groundwork/cache/runtime/missing")));
    err(B("std.files.write", S(".groundwork/cache/runtime/no-parent/file"), S("x")));
    err(B("std.files.remove", S(".groundwork/cache/runtime/missing")));
    CHECK(!B("std.files.unknown", path)); clear_error();
    CHECK(!B("std.files.read", O(pear_string("a\0b", 3)))); clear_error();
    write_fixture(".groundwork/cache/runtime/fixture/raw", "\xff"); err(B("std.files.read", S(".groundwork/cache/runtime/fixture/raw")));
    ok(B("std.files.remove", S(".groundwork/cache/runtime/fixture/raw")));
    const char *recording =
        "{\"version\":1,\"metadata\":{\"a\":true,\"b\":false,\"c\":null,\"d\":-2.5e+1},\"calls\":["
        "{\"effect\":\"std.files.Files\",\"operation\":\"read\",\"arguments\":[\"virtual\"],\"result\":{\"Ok\":\"saved\"}},"
        "{\"effect\":\"std.files.Files\",\"operation\":\"read\",\"arguments\":[\"virtual\"],\"result\":{\"Ok\":\"second\"}},"
        "{\"effect\":\"std.files.Files\",\"operation\":\"read\",\"arguments\":[\"bad\"],\"result\":{\"Err\":{\"type\":\"std.files.FileError\",\"message\":\"not found\"}}},"
        "{\"effect\":\"std.files.Files\",\"operation\":\"write\",\"arguments\":[\"never\",\"x\"],\"result\":{\"Ok\":null}}]}";
    write_fixture(".groundwork/cache/runtime/recording.json", recording);
    PearValue *replay = B("Replay", S(".groundwork/cache/runtime/recording"));
    PearProviderScope *scope = pear_provide(c, "std.files.Files", replay);
    text(ok(B("std.files.read", S("virtual"))), "saved");
    text(ok(B("std.files.read", S("virtual"))), "second");
    CHECK(!B("std.files.read", S("virtual"))); clear_error(); err(B("std.files.read", S("bad")));
    ok(B("std.files.write", S("never"), S("x")));
    /* A live existing path must still miss under Replay. */
    CHECK(!B("std.files.read", path)); clear_error();
    PearProviderScope *inner = pear_provide(c, "Other", replay);
    pear_end_provide(c, scope); clear_error();
    pear_end_provide(c, inner); pear_end_provide(c, scope); pear_end_provide(c, NULL);
    text(ok(B("std.files.read", path)), "hello \xc3\xa9");
    scope = pear_provide(c, "std.files.Files", I(1)); CHECK(!B("std.files.read", path)); clear_error(); pear_end_provide(c, scope);
    CHECK(!O(pear_effect_call(c, "Unknown", "read", 0, NULL))); clear_error();
    CHECK(!B("Replay", S(".groundwork/cache/runtime/absent"))); clear_error();
    const char *invalid[] = {
        "{}", "{\"version\":2,\"calls\":[]}", "{\"version\":1,\"calls\":[{}]}",
        "{\"version\":1,\"calls\":[{\"effect\":\"e\",\"operation\":\"o\",\"arguments\":[],\"result\":{\"Err\":{},\"Ok\":null}}]}",
        "{\"version\":1,\"calls\":[]} extra", "{\"version\":1,\"calls\":[],\"version\":1}",
        "{\"version\":1,\"calls\":[],\"x\":\"\\ud800\"}", "{\"version\":1,\"calls\":[],\"x\":\"\\udc00\"}",
        "{\"version\":1,\"calls\":[],\"x\":\"\\ud800\\u1234\"}", "{\"version\":1,\"calls\":[],\"x\":\"\\uZZZZ\"}",
        "{\"version\":1,\"calls\":[],\"x\":\"\\q\"}", "{\"version\":1,\"calls\":[],\"x\":\"\n\"}",
        "{\"version\":1,\"calls\":[],\"x\":1e}", "{\"version\":1,\"calls\":[],\"x\":1.}",
        "{\"version\":1,\"calls\":[],\"x\":-}", "{\"version\":1,\"calls\":[],\"x\":1e999}",
        "{\"version\":1,\"calls\":[],\"x\":18446744073709551616}",
        "{\"version\":1,\"calls\":[],\"x\":-9223372036854775809}",
        "{\"version\":1,\"calls\":[],\"x\":[1,]}", "{\"version\":1,\"calls\":[],\"x\":{\"x\" 1}}",
        "{\"version\":1,\"calls\":[],\"x\":\"unterminated", "[", "true", "\"\\", "{\"x\":1", "{\"x\":1 \"y\":2}"
    };
    for (size_t i = 0; i < sizeof(invalid) / sizeof(invalid[0]); ++i) {
        write_fixture(".groundwork/cache/runtime/bad.json", invalid[i]);
        CHECK(!B("Replay", S(".groundwork/cache/runtime/bad.json"))); clear_error();
    }
    const char *escaped = "{\"version\":1,\"calls\":[],\"x\":\"\\\"\\\\\\/\\b\\f\\n\\r\\t\\u0061\\u00e9\\u20ac\\ud83c\\udf50\",\"y\":18446744073709551615,\"z\":-42,\"a\":1.5}";
    write_fixture(".groundwork/cache/runtime/bad.json", escaped);
    CHECK(B("Replay", S(".groundwork/cache/runtime/bad.json")));
    ok(B("std.files.remove", path)); ok(B("std.files.remove", dir));
    CHECK(!remove(".groundwork/cache/runtime/recording.json")); CHECK(!remove(".groundwork/cache/runtime/bad.json"));
    finish();
}
static void temporal_crypto(void) {
    start();
    int64_t before = integer(ok(B("std.temporal.monotonic")));
    ok(B("std.temporal.sleep", N(12)));
    int64_t after = integer(ok(B("std.temporal.monotonic"))); CHECK(after - before >= 10);
    CHECK(integer(ok(B("std.temporal.now"))) > 1700000000000);
    text(ok(B("std.temporal.format", I(0))), "1970-01-01T00:00:00.000Z");
    text(ok(B("std.temporal.format", I(-1))), "1969-12-31T23:59:59.999Z");
    CHECK(integer(ok(B("std.temporal.parse", S("1970-01-01T00:00:00Z")))) == 0);
    CHECK(integer(ok(B("std.temporal.parse", S("1969-12-31T23:59:59.999Z")))) == -1);
    CHECK(integer(ok(B("std.temporal.parse", S("2000-02-29T12:30:45.123Z")))) == 951827445123LL);
    PearValue *early = B("std.temporal.parse", S("0001-01-01T00:00:00Z"));
    text(ok(B("std.temporal.format", (PearValue *)ok(early))), "0001-01-01T00:00:00.000Z");
    err(B("std.temporal.parse", S("bad")));
    err(B("std.temporal.parse", S("2001-02-29T00:00:00Z")));
    err(B("std.temporal.parse", S("2000-13-01T00:00:00Z")));
    err(B("std.temporal.parse", S("2000-01-01T00:00:60Z")));
    err(B("std.temporal.parse", S("2000-+1-01T00:00:00Z")));
    err(B("std.temporal.format", I(INT64_MAX)));
    err(B("std.temporal.nope", I(0)));
    PearValue *abc = B("std.data.bytes", S("abc"));
    bytes_hex(ok(B("std.crypto.sha256", abc)), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    PearValue *key = O(pear_bytes((const uint8_t *)"\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b", 20));
    bytes_hex(ok(B("std.crypto.hmac_sha256", key, B("std.data.bytes", S("Hi There")))),
              "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7");
    PearValue *random = B("std.crypto.random_bytes", N(32));
    CHECK(pear_length(c, ok(random)) == 32);
    CHECK(pear_length(c, ok(B("std.crypto.random_bytes", N(0)))) == 0);
    err(B("std.crypto.random_bytes", N(UINT64_MAX)));
    CHECK(pear_as_bool(c, B("std.crypto.constant_time_equal", abc, abc)));
    CHECK(!pear_as_bool(c, B("std.crypto.constant_time_equal", abc, B("std.data.bytes", S("abd")))));
    CHECK(!pear_as_bool(c, B("std.crypto.constant_time_equal", abc, B("std.data.bytes", S("a")))));
    err(B("std.crypto.nope", abc));
    finish();
}

typedef struct Server { int fd, http; } Server;
static void *server_run(void *pointer) {
    Server *server = pointer;
    int client = accept(server->fd, NULL, NULL); CHECK(client >= 0);
    char data[4096]; ssize_t n = recv(client, data, sizeof(data), 0); CHECK(n > 0);
    if (server->http) {
        const char *response = server->http == 1 ? "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\npear" :
            server->http == 2 ? "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n" :
            "HTTP/1.1 200 OK\r\nContent-Length: 1\r\nConnection: close\r\n\r\n\xff";
        CHECK(send(client, response, strlen(response), MSG_NOSIGNAL) == (ssize_t)strlen(response));
    } else CHECK(send(client, data, (size_t)n, MSG_NOSIGNAL) == n);
    close(client); close(server->fd); return NULL;
}
static unsigned server_start(Server *server, pthread_t *thread, int http) {
    server->fd = socket(AF_INET, SOCK_STREAM, 0); CHECK(server->fd >= 0); server->http = http;
    struct sockaddr_in address = {0}; address.sin_family = AF_INET; address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
#ifdef __APPLE__
    address.sin_len = sizeof(address);
#endif
    CHECK(!bind(server->fd, (struct sockaddr *)&address, sizeof(address))); CHECK(!listen(server->fd, 1));
    socklen_t n = sizeof(address); CHECK(!getsockname(server->fd, (struct sockaddr *)&address, &n));
    CHECK(!pthread_create(thread, NULL, server_run, server)); return ntohs(address.sin_port);
}
static void network_server(void) {
    start();
    PearValue *host = S("127.0.0.1");
    err(B("std.net.tcp_listen", S(""), N(0)));
    err(B("std.net.tcp_listen", S("0"), N(0)));
    err(B("std.net.tcp_listen", O(pear_string("127.0.0.1\0x", 11)), N(0)));
    err(B("std.net.tcp_listen", host, N(65536)));
    PearValue *listener = (PearValue *)ok(B("std.net.tcp_listen", host, N(0)));
    PearValue *port = (PearValue *)ok(B("std.net.tcp_local_port", listener));
    CHECK(integer(port) > 0 && integer(port) <= 65535);
    err(B("std.net.tcp_listen", host, port));
    err(B("std.net.tcp_send", listener, B("std.data.bytes", S(""))));
    err(B("std.net.tcp_receive", listener, N(1)));
    for (long failure = 0; ; ++failure) {
        CHECK(failure < 16);
        PearValue *client = (PearValue *)ok(B("std.net.tcp_connect", host, port));
        fail_allocation = failure;
        PearValue *accepted = pear_builtin(c, "std.net.tcp_accept", 1, &listener);
        fail_allocation = -1;
        int success = accepted != NULL;
        if (!accepted) {
            clear_error();
        } else {
            PearValue *stream = (PearValue *)ok(accepted);
            CHECK(pear_equal(ok(B("std.net.tcp_local_port", stream)), port));
            err(B("std.net.tcp_accept", stream));
            int options[] = {SO_RCVTIMEO, SO_SNDTIMEO};
            for (size_t i = 0; i < 2; ++i) {
                struct timeval timeout;
                socklen_t n = sizeof(timeout);
                CHECK(!getsockopt(stream->as.resource->descriptor, SOL_SOCKET, options[i], &timeout, &n));
                CHECK(timeout.tv_sec == 5);
            }
            ok(B("std.net.close", listener));
            err(B("std.net.tcp_accept", listener));
            err(B("std.net.tcp_local_port", listener));
            err(B("std.net.close", listener));
            ok(B("std.net.tcp_send", stream, B("std.data.bytes", S("x"))));
            bytes_hex(ok(B("std.net.tcp_receive", client, N(1))), "78");
        }
        pear_drop(c, accepted);
        CHECK(pear_length(c, ok(B("std.net.tcp_receive", client, N(1)))) == 0);
        ok(B("std.net.close", client));
        if (success) break;
    }
    finish();
}
static void network(void) {
    start(); Server server; pthread_t thread; char url[128];
    for (int kind = 1; kind <= 4; ++kind) {
        unsigned port = server_start(&server, &thread, kind == 4 ? 1 : kind);
        snprintf(url, sizeof(url), "http://127.0.0.1:%u/fixture", port);
        PearValue *result = kind == 4 ? B("std.net.request", S("POST"), S(url), S("payload")) : B("std.net.get", S(url));
        if (kind == 1 || kind == 4) text(ok(result), "pear"); else err(result);
        CHECK(!pthread_join(thread, NULL));
    }
    unsigned port = server_start(&server, &thread, 0);
    PearValue *socket_value = (PearValue *)ok(B("std.net.tcp_connect", S("127.0.0.1"), N(port)));
    CHECK(integer(ok(B("std.net.tcp_send", socket_value, B("std.data.bytes", S("hello"))))) == 5);
    bytes_hex(ok(B("std.net.tcp_receive", socket_value, N(50))), "68656c6c6f");
    CHECK(!pthread_join(thread, NULL));
    CHECK(pear_length(c, ok(B("std.net.tcp_receive", socket_value, N(10)))) == 0);
    err(B("std.net.tcp_receive", socket_value, N(UINT64_MAX)));
    err(B("std.net.unknown", socket_value, N(0)));
    ok(B("std.net.close", socket_value)); err(B("std.net.close", socket_value));
    err(B("std.net.tcp_connect", S("127.0.0.1"), N(port)));
    err(B("std.net.tcp_connect", S("127.0.0.1"), N(0)));
    err(B("std.net.tcp_connect", S("127.0.0.1"), N(65536)));
    err(B("std.net.get", S("file:///not-allowed")));
    err(B("std.net.get", S(url)));
    err(B("std.net.request", S("GET\r\nX: y"), S(url), S("")));
    finish();
}
static atomic_int active, peak, completed, cancelled_seen;
static PearValue *overlap(PearContext *context, size_t n, PearValue *const *args) {
    CHECK(n == 1); (void)args;
    int now = atomic_fetch_add(&active, 1) + 1, previous = atomic_load(&peak);
    while (now > previous && !atomic_compare_exchange_weak(&peak, &previous, now)) {}
    PearValue *delay = pear_nat(40), *result = pear_builtin(context, "std.temporal.sleep", 1, &delay);
    pear_drop(context, delay); pear_drop(context, result);
    atomic_fetch_sub(&active, 1); atomic_fetch_add(&completed, 1);
    return pear_int(42);
}
static PearValue *fail_task(PearContext *context, size_t n, PearValue *const *args) {
    (void)n; (void)args;
    struct timespec delay = {0, 10000000}; nanosleep(&delay, NULL);
    return error_result(context, "FirstCause", "original failure");
}
static PearValue *cancel_task(PearContext *context, size_t n, PearValue *const *args) {
    (void)n; (void)args;
    while (!pear_cancelled(context)) { struct timespec delay = {0, 1000000}; nanosleep(&delay, NULL); }
    atomic_fetch_add(&cancelled_seen, 1);
    PearValue *delay = pear_nat(1), *result = temporal_call(context, "sleep", 1, &delay);
    pear_drop(context, delay); return result;
}
static PearValue *mut_task(PearContext *context, size_t n, PearValue *const *args) {
    CHECK(n == 1); PearValue *value = pear_int(77); pear_assign(context, args[0], value); pear_drop(context, value);
    return pear_unit();
}
static PearValue *read_task(PearContext *context, size_t n, PearValue *const *args) {
    return pear_effect_call(context, "std.files.Files", "read", n, args);
}
static PearValue *lock_task(PearContext *context, size_t n, PearValue *const *args) {
    CHECK(n == 1);
    PearValue *result = pear_builtin(context, "std.concurrency.acquire", 1, args);
    CHECK(pear_result_is_ok(context, result)); pear_drop(context, result);
    PearValue *global = pear_global(context, "count"), *one = pear_int(1);
    PearValue *next = pear_binary(context, "+", global, one); pear_assign(context, global, next);
    pear_drop(context, one); pear_drop(context, next);
    result = pear_builtin(context, "std.concurrency.release", 1, args);
    return result;
}
static PearValue *provider_method(PearContext *context, size_t n, PearValue *const *args) {
    CHECK(n == 2); return pear_result(1, pear_clone(context, args[1]));
}
static PearValue *nested_exit(PearContext *context, size_t n, PearValue *const *args) {
    (void)n; (void)args;
    PearTaskGroup *group = pear_scope_enter(context);
    pear_drop(context, pear_spawn(context, group, "fail", 0, NULL));
    return pear_unit();
}
static PearValue *batch_index(PearContext *context, size_t n, PearValue *const *args) {
    (void)n;
    return pear_nat(pear_as_nat(context, args[1]) + args[0]->as.text.size);
}
static atomic_int batch_second_completed;
static PearValue *batch_bytes_item(PearContext *context, size_t n, PearValue *const *args) {
    (void)n;
    uint64_t index = pear_as_nat(context, args[1]);
    if (index == 1) atomic_store(&batch_second_completed, 1);
    if (index == 0) {
        for (unsigned i = 0; i < 5000 && !atomic_load(&batch_second_completed); ++i) {
            struct timespec delay = {0, 1000000}; nanosleep(&delay, NULL);
        }
        if (!atomic_load(&batch_second_completed)) { pear_fail(context, "batch overlap timed out"); return NULL; }
    }
    uint8_t bytes[] = {(uint8_t)args[0]->as.text.size, (uint8_t)index};
    return pear_bytes(bytes, sizeof(bytes));
}
static PearValue *batch_borrowed_item(PearContext *context, size_t n, PearValue *const *args) {
    (void)context; (void)n;
    return args[0];
}
static PearValue *batch_global(PearContext *context, size_t n, PearValue *const *args) {
    (void)n; (void)args;
    pear_global(context, "batch-global");
    return NULL;
}
static PearValue *batch_global_write(PearContext *context, size_t n, PearValue *const *args) {
    (void)n; (void)args;
    pear_global_set(context, "batch-global", pear_nat(2));
    return NULL;
}
static PearValue *batch_spawn_global(PearContext *context, size_t n, PearValue *const *args) {
    (void)n; (void)args;
    PearContext *child = child_context(context, NULL);
    if (!child) return NULL;
    pear_global(child, "batch-global");
    if (pear_context_failed(child)) pear_fail(context, pear_context_error(child));
    pear_context_free(child);
    return NULL;
}
static PearValue *batch_nested_pool(PearContext *context, size_t n, PearValue *const *args) {
    (void)n; (void)args;
    PearValue *size = pear_nat(2);
    PearValue *result = pear_builtin(context, "std.concurrency.pool", 1, &size);
    pear_drop(context, size);
    int rejected = result && !pear_result_is_ok(context, result);
    pear_drop(context, result);
    return pear_nat((uint64_t)rejected);
}
static PearValue *batch_nested_spawn(PearContext *context, size_t n, PearValue *const *args) {
    (void)n; (void)args;
    PearTaskGroup *group = pear_scope_enter(context);
    pear_drop(context, pear_spawn(context, group, "batch_child", 0, NULL));
    return NULL;
}
static PearValue *batch_failed_scope(PearContext *context, size_t n, PearValue *const *args) {
    (void)n; (void)args;
    PearTaskGroup *group = pear_scope_enter(context);
    pear_scope_fail(context, group, error_result(context, "ChildError", "unfinished scope"));
    return pear_nat(42);
}
static PearValue *batch_child(PearContext *context, size_t n, PearValue *const *args) {
    (void)context; (void)n; (void)args;
    return pear_unit();
}
static void batches(void) {
    start();
    pear_register(c, "batch_index", batch_index, "rr");
    pear_register(c, "batch_bytes_item", batch_bytes_item, "rr");
    pear_register(c, "batch_borrowed_item", batch_borrowed_item, "rr");
    pear_register(c, "batch_global", batch_global, "rr");
    pear_register(c, "batch_global_write", batch_global_write, "rr");
    pear_register(c, "batch_spawn_global", batch_spawn_global, "rr");
    pear_register(c, "batch_nested_pool", batch_nested_pool, "rr");
    pear_register(c, "batch_nested_spawn", batch_nested_spawn, "rr");
    pear_register(c, "batch_failed_scope", batch_failed_scope, "rr");
    pear_register(c, "batch_child", batch_child, "");
    pear_global_set(c, "batch-global", pear_nat(1));
    err(B("std.concurrency.pool", N(0)));
    PearValue *pool = (PearValue *)ok(B("std.concurrency.pool", N(2)));
    BatchPool *implementation = pool->as.resource->state;
    pthread_t first_worker = implementation->workers[0].thread;
    PearValue *bytes = O(pear_bytes((const uint8_t *)"abc", 3));
    PearValue *items[] = {bytes, bytes, bytes, bytes, bytes};
    PearValue *input = O(pear_sequence(c, PEAR_LIST, 5, items));
    PearValue *callback = O(pear_function(c, "batch_index", 0, NULL));
    for (unsigned round = 0; round < 2; ++round) {
        const PearValue *output = ok(B("std.concurrency.batch", pool, input, callback));
        CHECK(pear_length(c, output) == 5);
        for (size_t i = 0; i < 5; ++i) CHECK(pear_as_nat(c, pear_item(c, output, i)) == i + 3);
    }
    CHECK(pool->as.resource->state == implementation && pthread_equal(first_worker, implementation->workers[0].thread));
    PearValue *bytes_callback = O(pear_function(c, "batch_bytes_item", 0, NULL));
    const PearValue *byte_results = ok(B("std.concurrency.batch_bytes", pool, input, bytes_callback));
    for (size_t i = 0; i < 5; ++i) {
        const PearValue *value = pear_item(c, byte_results, i);
        CHECK(value->tag == PEAR_BYTES && value->as.text.size == 2);
        CHECK((unsigned char)value->as.text.bytes[0] == 3 && (unsigned char)value->as.text.bytes[1] == i);
    }
    PearValue *borrowed = O(pear_function(c, "batch_borrowed_item", 0, NULL));
    CHECK(!B("std.concurrency.batch_bytes", pool, input, borrowed));
    CHECK(strstr(pear_context_error(c), "batch callback returned a borrowed input"));
    clear_error();
    PearValue *empty_input = O(pear_sequence(c, PEAR_LIST, 0, NULL));
    const PearValue *empty = ok(B("std.concurrency.batch", pool, empty_input, callback));
    CHECK(pear_length(c, empty) == 0);
    PearValue *captured[] = {pear_nat(1)};
    PearValue *closure = O(pear_function(c, "batch_index", 1, captured));
    err(B("std.concurrency.batch", pool, input, closure));
    const char *names[] = {"batch_global", "batch_global_write", "batch_spawn_global"};
    for (size_t i = 0; i < 3; ++i) {
        PearValue *unsafe = O(pear_function(c, names[i], 0, NULL));
        CHECK(!B("std.concurrency.batch", pool, input, unsafe));
        CHECK(strstr(pear_context_error(c), "batch callbacks cannot access globals"));
        clear_error();
    }
    CHECK(pear_as_nat(c, pear_global(c, "batch-global")) == 1);
    PearValue *nested_pool = O(pear_function(c, "batch_nested_pool", 0, NULL));
    const PearValue *nested = ok(B("std.concurrency.batch", pool, input, nested_pool));
    CHECK(pear_as_nat(c, pear_item(c, nested, 0)) == 1);
    PearValue *nested_spawn = O(pear_function(c, "batch_nested_spawn", 0, NULL));
    CHECK(!B("std.concurrency.batch", pool, input, nested_spawn));
    CHECK(strstr(pear_context_error(c), "batch callbacks cannot spawn tasks"));
    clear_error();
    PearValue *failed_scope = O(pear_function(c, "batch_failed_scope", 0, NULL));
    CHECK(!B("std.concurrency.batch", pool, input, failed_scope));
    CHECK(strstr(pear_context_error(c), "batch callback child failed"));
    clear_error();
    PearValue *arguments[] = {pool, input, callback};
    fail_allocation = 2;
    CHECK(!batch_run(c, arguments, 0));
    fail_allocation = -1;
    CHECK(strstr(pear_context_error(c), "out of memory"));
    clear_error();
    CHECK(pear_length(c, ok(B("std.concurrency.batch", pool, input, callback))) == 5);
    PearTaskGroup *group = pear_scope_enter(c);
    pear_scope_fail(c, group, error_result(c, "FirstCause", "first batch failure"));
    CHECK(!B("std.concurrency.batch", pool, input, callback));
    CHECK(c->cancellation_fault);
    PearValue *failure = O(pear_scope_leave(c, group));
    err(failure);
    text(pear_field(c, pear_result_value(c, failure), "message"), "first batch failure");
    CHECK(!pear_context_failed(c));
    finish();
}
static void concurrency(void) {
    start(); atomic_store(&active, 0); atomic_store(&peak, 0); atomic_store(&completed, 0); atomic_store(&cancelled_seen, 0);
    pear_register(c, "overlap", overlap, "r"); pear_register(c, "take", take_identity, "t");
    pear_register(c, "mutate", mut_task, "m"); pear_register(c, "fail", fail_task, ""); pear_register(c, "cancel", cancel_task, "");
    pear_register(c, "read", read_task, "r"); pear_register(c, "add", add, "rr"); pear_register(c, "locked", lock_task, "r");
    PearTaskGroup *group = pear_scope_enter(c);
    PearValue *argument = I(1);
    PearValue *first = O(pear_spawn(c, group, "overlap", 1, &argument));
    PearValue *second = pear_spawn(c, group, "overlap", 1, &argument);
    pear_drop(c, second); /* Dropping a handle must not detach its child. */
    CHECK(integer(O(pear_await(c, first))) == 42);
    CHECK(integer(O(pear_await(c, first))) == 42);
    CHECK(pear_equal(first, O(pear_clone(c, first))));
    ok(O(pear_scope_leave(c, group))); CHECK(atomic_load(&completed) == 2 && atomic_load(&peak) >= 2);
    group = pear_scope_enter(c);
    PearValue *owned = pear_int(9); PearValue *task = O(pear_spawn(c, group, "take", 1, &owned));
    CHECK(integer(O(pear_await(c, task))) == 9);
    PearValue *mutated = I(0); O(pear_spawn(c, group, "mutate", 1, &mutated));
    ok(O(pear_scope_leave(c, group))); CHECK(integer(mutated) == 77);
    group = pear_scope_enter(c);
    O(pear_spawn(c, group, "cancel", 0, NULL)); O(pear_spawn(c, group, "fail", 0, NULL));
    PearValue *failure = O(pear_scope_leave(c, group)); err(failure);
    CHECK(!strcmp(pear_class_name(c, pear_result_value(c, failure)), "FirstCause"));
    CHECK(atomic_load(&cancelled_seen) == 1);
    group = pear_scope_enter(c);
    O(pear_spawn(c, group, "fail", 0, NULL));
    while (!atomic_load(&group->cancelled)) sched_yield();
    owned = pear_int(9); CHECK(!pear_spawn(c, group, "take", 1, &owned));
    failure = O(pear_scope_leave(c, group)); err(failure);
    CHECK(!strcmp(pear_class_name(c, pear_result_value(c, failure)), "FirstCause"));
    pear_register(c, "nested_exit", nested_exit, "");
    group = pear_scope_enter(c);
    O(pear_spawn(c, group, "nested_exit", 0, NULL));
    failure = O(pear_scope_leave(c, group)); err(failure);
    CHECK(!strcmp(pear_class_name(c, pear_result_value(c, failure)), "FirstCause"));
    group = pear_scope_enter(c);
    PearValue *captures[] = {pear_int(10)};
    PearValue *closure = O(pear_function(c, "add", 1, captures)); argument = I(7);
    task = O(pear_spawn_invoke(c, group, closure, 1, &argument));
    CHECK(integer(O(pear_await(c, task))) == 17); ok(O(pear_scope_leave(c, group)));
    PearValue *zero = O(pear_function(c, "fail", 0, NULL));
    err(B("std.concurrency.thread", zero));
    group = pear_scope_enter(c);
    PearValue *thread_value = (PearValue *)ok(B("std.concurrency.thread", zero));
    err(B("std.concurrency.join", thread_value)); err(O(pear_scope_leave(c, group)));
    PearValue *lock = (PearValue *)ok(B("std.concurrency.lock"));
    ok(B("std.concurrency.acquire", lock)); err(B("std.concurrency.acquire", lock));
    ok(B("std.concurrency.release", lock)); err(B("std.concurrency.release", lock));
    err(B("std.concurrency.nope", lock));
    pear_global_set(c, "count", pear_int(0)); group = pear_scope_enter(c);
    for (unsigned i = 0; i < 16; ++i) O(pear_spawn(c, group, "locked", 1, &lock));
    ok(O(pear_scope_leave(c, group))); CHECK(integer(pear_global(c, "count")) == 16);
    write_fixture(".groundwork/cache/runtime/tasks.json", "{\"version\":1,\"calls\":["
                  "{\"effect\":\"std.files.Files\",\"operation\":\"read\",\"arguments\":[\"same\"],\"result\":{\"Ok\":\"one\"}},"
                  "{\"effect\":\"std.files.Files\",\"operation\":\"read\",\"arguments\":[\"same\"],\"result\":{\"Ok\":\"two\"}}]}");
    PearValue *replay = B("Replay", S(".groundwork/cache/runtime/tasks.json"));
    PearProviderScope *scope = pear_provide(c, "std.files.Files", replay);
    group = pear_scope_enter(c); argument = S("same");
    first = O(pear_spawn(c, group, "read", 1, &argument)); second = O(pear_spawn(c, group, "read", 1, &argument));
    PearValue *a = O(pear_await(c, first)), *b = O(pear_await(c, second));
    CHECK(!pear_equal(ok(a), ok(b)));
    ok(O(pear_scope_leave(c, group)));
    CHECK(!B("std.files.read", argument)); clear_error(); pear_end_provide(c, scope); CHECK(!remove(".groundwork/cache/runtime/tasks.json"));
    pear_register(c, "Provider.read", provider_method, "rr");
    PearValue *provider = O(pear_object(c, "Provider", 0, NULL, NULL, NULL));
    scope = pear_provide(c, "std.files.Files", provider);
    text(ok(B("std.files.read", S("implemented"))), "implemented"); pear_end_provide(c, scope);
    CHECK(!pear_await(c, I(0))); clear_error();
    CHECK(!pear_spawn(c, NULL, "overlap", 1, &argument)); clear_error();
    group = pear_scope_enter(c); CHECK(!pear_scope_leave(c, NULL)); clear_error();
    CHECK(!pear_spawn(c, group, "overlap", 0, NULL)); clear_error();
    CHECK(!pear_spawn_invoke(c, group, I(0), 0, NULL)); clear_error();
    PearValue *mutable_capture[] = {pear_int(1)};
    PearValue *invalid = O(pear_function(c, "mutate", 1, mutable_capture));
    CHECK(!pear_spawn_invoke(c, group, invalid, 0, NULL)); clear_error();
    pear_fail(c, "body exit"); CHECK(!O(pear_scope_leave(c, group))); clear_error();
    CHECK(!pear_cancelled(NULL));
    finish();
    /* Context destruction must also join an unclosed scope. */
    start(); pear_register(c, "overlap", overlap, "r"); group = pear_scope_enter(c); argument = I(1);
    pear_drop(c, pear_spawn(c, group, "overlap", 1, &argument)); finish(); CHECK(atomic_load(&completed) == 3);
    start(); pear_register(c, "take", take_identity, "t"); group = pear_scope_enter(c);
    owned = pear_int(1); pear_global_set(c, "task", pear_spawn(c, group, "take", 1, &owned));
    ok(O(pear_scope_leave(c, group))); finish();
}

static void allocation_cleanup(void) {
    start();
    PearValue *items[] = {S("key"), I(4)}, *nested = O(pear_sequence(c, PEAR_LIST, 2, items));
    const char *names[] = {"nested"};
    for (long index = 0; index < 20; ++index) {
        fail_allocation = index;
        PearValue *v = pear_object(c, "Allocation", 1, names, &nested, NULL);
        fail_allocation = -1; pear_drop(c, v); c->error[0] = 0;
        fail_allocation = index;
        v = pear_map(c, 2, items, items);
        fail_allocation = -1; pear_drop(c, v); c->error[0] = 0;
        fail_allocation = index;
        v = pear_sequence(c, PEAR_LIST, 2, items);
        fail_allocation = -1; pear_drop(c, v); c->error[0] = 0;
        fail_allocation = index;
        PearProviderScope *scope = pear_provide(c, "Effect", nested);
        fail_allocation = -1; pear_end_provide(c, scope); c->error[0] = 0;
    }
    for (long index = 0; index < 5; ++index) {
        fail_allocation = index; PearContext *context = pear_context_new(); fail_allocation = -1; pear_context_free(context);
    }
    PearValue *payload = pear_int(1);
    fail_allocation = 0; CHECK(!pear_result(1, payload)); fail_allocation = -1; c->error[0] = 0;
    finish();
}
static PearValue *linear_task(PearContext *context, size_t n, PearValue *const *args) {
    (void)context;
    CHECK(n == 1);
    return pear_result(1, args[0]);
}
static PearValue *borrow_linear(PearContext *context, size_t n, PearValue *const *args) {
    CHECK(n == 1);
    return pear_clone(context, pear_field(context, args[0], "nested"));
}
static PearValue *failure_linear(PearContext *context, size_t n, PearValue *const *args) {
    (void)context; CHECK(n == 1); return pear_result(0, args[0]);
}
static void move_identity(void) {
    start(); destructors = 0;
    const char *names[] = {"nested"};
    PearValue *label = object(c, I(1)), *original = label;
    CHECK(!pear_is_copyable(label));
    CHECK(!pear_clone(c, label)); clear_error();
    PearValue *result = pear_result(1, label);
    label = pear_result_take(c, result); CHECK(label == original);
    CHECK(!pear_result_take(c, result)); clear_error(); pear_drop(c, result);
    CHECK(destructors == 0); pear_drop(c, label); CHECK(destructors == 1);
    label = object(c, I(2)); original = label;
    PearValue *shelf = pear_object_owned(c, "Shelf", 1, names, &label, NULL);
    CHECK(pear_field(c, shelf, "nested") == original && !pear_is_copyable(shelf));
    PearValue *independent = pear_with(c, shelf, 0, NULL, NULL);
    CHECK(independent && pear_field(c, independent, "nested") != original);
    pear_drop(c, shelf); CHECK(destructors == 2); pear_drop(c, independent); CHECK(destructors == 3);
    PearValue *members[] = {object(c, I(3)), object(c, I(4))};
    PearValue *list = pear_sequence_owned(c, PEAR_LIST, 2, members);
    CHECK(!pear_is_copyable(list));
    PearValue *element = pear_index_take(c, list, I(0)); CHECK(element == members[0]);
    CHECK(pear_tag(pear_index(c, list, I(0))) == PEAR_UNIT);
    pear_drop(c, element); CHECK(destructors == 4);
    pear_set_index_owned(c, list, I(1), object(c, I(5))); CHECK(destructors == 5);
    pear_drop(c, list); CHECK(destructors == 6);
    PearValue *keys[] = {pear_string("x", 1), pear_string("x", 1)};
    PearValue *values[] = {object(c, I(6)), object(c, I(7))};
    PearValue *map = pear_map_owned(c, 2, keys, values); CHECK(destructors == 7);
    pear_set_index_owned(c, map, S("y"), object(c, I(8)));
    element = pear_index_take(c, map, S("x")); CHECK(element == values[1]);
    pear_drop(c, element); pear_drop(c, map); CHECK(destructors == 9);
    PearValue *destination = pear_int(0);
    pear_assign_owned(c, destination, object(c, I(9))); CHECK(!pear_is_copyable(destination));
    pear_set_field_owned(c, destination, "nested", pear_int(123)); CHECK(integer(pear_field(c, destination, "nested")) == 123);
    pear_drop(c, destination); CHECK(destructors == 10);
    pear_register(c, "linear_task", linear_task, "t");
    pear_register(c, "borrow_linear", borrow_linear, "r");
    pear_register(c, "failure_linear", failure_linear, "t");
    PearTaskGroup *group = pear_scope_enter(c);
    label = object(c, I(10)); original = label;
    PearValue *task = O(pear_spawn(c, group, "linear_task", 1, &label));
    result = pear_await(c, task); label = pear_result_take(c, result);
    CHECK(label == original && destructors == 10);
    CHECK(!pear_await(c, task)); clear_error(); pear_drop(c, result);
    ok(O(pear_scope_leave(c, group))); pear_drop(c, label); CHECK(destructors == 11);
    group = pear_scope_enter(c); label = object(c, I(11));
    task = O(pear_spawn(c, group, "borrow_linear", 1, &label));
    CHECK(integer(O(pear_await_take(c, task))) == 11);
    CHECK(!pear_await_take(c, task)); clear_error();
    ok(O(pear_scope_leave(c, group))); CHECK(destructors == 11); pear_drop(c, label); CHECK(destructors == 12);
    group = pear_scope_enter(c); label = object(c, I(12)); original = label;
    task = O(pear_spawn(c, group, "failure_linear", 1, &label));
    result = pear_await_take(c, task); CHECK(pear_result_value(c, result) == original);
    PearValue *first_error = pear_result_take(c, result); pear_drop(c, result);
    result = pear_scope_leave(c, group); CHECK(pear_result_value(c, result) == original);
    pear_drop(c, first_error); CHECK(destructors == 12); pear_drop(c, result); CHECK(destructors == 13);
    /* A body error cancels children and remains the first cause. */
    pear_register(c, "cancel", cancel_task, "");
    group = pear_scope_enter(c);
    O(pear_spawn(c, group, "cancel", 0, NULL));
    label = object(c, I(13)); original = label;
    pear_scope_fail(c, group, pear_result(0, label));
    pear_scope_fail(c, group, pear_result(0, object(c, I(14)))); CHECK(destructors == 14);
    label = object(c, I(15)); CHECK(!pear_spawn(c, group, "linear_task", 1, &label)); clear_error(); CHECK(destructors == 15);
    result = pear_scope_leave(c, group); CHECK(pear_result_value(c, result) == original);
    pear_drop(c, result); CHECK(destructors == 16);
    PearValue *lock = concurrency_call(c, "lock", 0, NULL);
    PearValue *resource = pear_result_take(c, lock); pear_drop(c, lock);
    PearValue *box = pear_object_owned(c, "ResourceBox", 1, names, &resource, NULL);
    CHECK(!pear_with(c, box, 0, NULL, NULL)); clear_error(); pear_drop(c, box);
    /* All consuming error paths release their inputs exactly once. */
    PearValue *bad_items[] = {object(c, I(0))};
    CHECK(!pear_sequence_owned(c, PEAR_INT, 1, bad_items)); clear_error(); CHECK(destructors == 17);
    bad_items[0] = object(c, I(0)); CHECK(!pear_object_owned(c, NULL, 1, names, bad_items, NULL)); clear_error(); CHECK(destructors == 18);
    pear_set_field_owned(c, I(0), "field", object(c, I(0))); clear_error(); CHECK(destructors == 19);
    PearValue *plain = O(pear_object(c, "Plain", 0, NULL, NULL, NULL));
    pear_set_field_owned(c, plain, "missing", object(c, I(0))); clear_error(); CHECK(destructors == 20);
    pear_set_index_owned(c, I(0), I(0), object(c, I(0))); clear_error(); CHECK(destructors == 21);
    PearValue *empty = B("std.data.list");
    pear_set_index_owned(c, empty, I(0), object(c, I(0))); clear_error(); CHECK(destructors == 22);
    pear_freeze(empty); pear_set_index_owned(c, empty, I(0), object(c, I(0))); clear_error(); CHECK(destructors == 23);
    pear_assign_owned(c, empty, object(c, I(0))); clear_error(); CHECK(destructors == 24);
    CHECK(!pear_index_take(c, empty, I(0))); clear_error();
    CHECK(!pear_index_take(c, I(0), I(0))); clear_error();
    CHECK(!pear_index_take(c, B("std.data.map"), S("x"))); clear_error();
    CHECK(!pear_index_take(c, B("std.data.list"), I(0))); clear_error();
    CHECK(!pear_result_take(c, I(0))); clear_error();
    CHECK(!pear_await_take(c, I(0))); clear_error();
    pear_scope_fail(c, NULL, pear_result(0, object(c, I(0)))); clear_error(); CHECK(destructors == 25);
    finish();
}
static void print_destructor(PearContext *context, PearValue *value) {
    (void)value;
    PearValue *text_value = pear_string("cleanup", 7);
    PearValue *result = pear_builtin(context, "log", 1, &text_value);
    pear_drop(context, result); pear_drop(context, text_value);
}
static void output_and_failures(void) {
    start();
    const char *out = ".groundwork/cache/runtime/stdout.txt", *error = ".groundwork/cache/runtime/stderr.txt";
    pear_set_output(c, out, error);
    PearValue *list = O(pear_sequence(c, PEAR_LIST, 2, (PearValue *[]){I(1), S("a")}));
    PearValue *tuple = O(pear_sequence(c, PEAR_TUPLE, 2, (PearValue *[]){N(2), O(pear_bool(1))}));
    PearValue *set = O(pear_sequence(c, PEAR_SET, 1, (PearValue *[]){O(pear_float(2.5))}));
    PearValue *map = O(pear_map(c, 1, (PearValue *[]){S("key")}, (PearValue *[]){I(3)}));
    PearValue *object_value = O(pear_object(c, "Printable", 2, (const char *[]){"x", "y"}, (PearValue *[]){I(1), list}, NULL));
    B("log", list); B("print", tuple); B("log", set); B("log", map); B("log", object_value);
    B("log", O(pear_unit())); B("log", O(pear_bool(0))); B("log", B("std.data.bytes", S("a")));
    B("log", B("Ok", I(1))); B("log", B("Err", S("bad")));
    B("log", O(pear_function(c, "f", 0, NULL))); B("log", B("std.concurrency.lock"));
    pear_report_error(c, S("expected error")); pear_report_error(c, NULL);
    pear_set_output(c, ".groundwork/cache/runtime/no-directory/out", NULL); clear_error();
    pear_set_output(c, ".groundwork/cache/runtime/unused", ".groundwork/cache/runtime/no-directory/err"); clear_error();
    B("log", S("preserved"));
    PearValue *cleanup = pear_object(c, "Cleanup", 0, NULL, NULL, print_destructor);
    pear_fail(c, "earlier failure"); pear_drop(c, cleanup); clear_error();
    cleanup = pear_object(c, "Cleanup", 0, NULL, NULL, print_destructor);
    fail_allocation = 0; CHECK(!pear_result(1, cleanup)); fail_allocation = -1;
    pear_set_output(c, NULL, NULL);
    text(ok(O(read_file(c, error, "FileError"))), "expected error\n<missing>\n");
    const PearValue *output = ok(O(read_file(c, out, "FileError")));
    CHECK(strstr(pear_as_string(c, output, NULL), "[1, a]\n(2, true)\n[2.5]\n{key: 3}\nPrintable{x: 1, y: [1, a]}\n"));
    CHECK(strstr(pear_as_string(c, output, NULL), "preserved\n"));
    CHECK(strstr(pear_as_string(c, output, NULL), "cleanup\ncleanup\n"));
    CHECK(!remove(out)); CHECK(!remove(error)); CHECK(!remove(".groundwork/cache/runtime/unused"));
    finish();
}
static PearValue *borrow_index(PearContext *context, size_t count, PearValue *const *args) {
    CHECK(count == 1);
    PearValue *index = pear_nat(1);
    const PearValue *text_value = pear_field(context, args[0], "nested");
    PearValue *result = pear_clone(context, pear_index(context, text_value, index));
    pear_drop(context, index); return result;
}
static void shared_read_loan(void) {
    start(); destructors = 0;
    pear_register(c, "borrow_index", borrow_index, "r");
    PearValue *loan = object(c, S("a\xc3\xa9"));
    PearTaskGroup *group = pear_scope_enter(c);
    PearValue *tasks[16];
    for (size_t i = 0; i < 16; ++i) tasks[i] = O(pear_spawn(c, group, "borrow_index", 1, &loan));
    for (size_t i = 0; i < 16; ++i) text(O(pear_await(c, tasks[i])), "\xc3\xa9");
    ok(O(pear_scope_leave(c, group))); CHECK(!destructors);
    pear_drop(c, loan); CHECK(destructors == 1);
    finish();
}
static void recording_destructor(PearContext *context, PearValue *v) {
    (void)v;
    const char *name = ".groundwork/cache/runtime/capture-source";
    PearValue *path = pear_string(name, strlen(name));
    PearValue *result = pear_effect_call(context, "std.files.Files", "exists", 1, &path);
    pear_drop(context, path); pear_drop(context, result);
}
static PearValue *recording_mutation(PearContext *context, size_t count, PearValue *const *args) {
    CHECK(count == 2);
    PearValue *index = pear_nat(0), *value = pear_int(2);
    pear_set_index(context, args[1], index, value);
    pear_drop(context, index); pear_drop(context, value);
    return pear_result(1, pear_unit());
}
static void capture_replay(void) {
    start();
    const char *record = ".groundwork/cache/runtime/capture";
    PearValue *path = S(".groundwork/cache/runtime/capture-source");
    ok(B("std.files.write", path, S("original\n\"text\"\\\t\xc3\xa9")));
    pear_record_begin(c, record);
    pear_record_begin(c, record); clear_error();
    text(ok(B("std.files.read", path)), "original\n\"text\"\\\t\xc3\xa9");
    err(B("std.files.read", S(".groundwork/cache/runtime/not-there")));
    CHECK(pear_as_bool(c, ok(B("std.files.exists", path))));
    CHECK(!pear_as_bool(c, ok(B("std.files.exists", S(".groundwork/cache/runtime/not-there")))));
    PearValue *directory = S(".groundwork/cache/runtime/capture-dir");
    ok(B("std.files.mkdir", directory));
    ok(B("std.files.write", S(".groundwork/cache/runtime/capture-dir/one"), S("one")));
    CHECK(pear_length(c, ok(B("std.files.list", directory))) == 1);
    ok(B("std.files.remove", S(".groundwork/cache/runtime/capture-dir/one")));
    ok(B("std.files.remove", directory));
    pear_register(c, "read", read_task, "r");
    PearTaskGroup *group = pear_scope_enter(c);
    PearValue *tasks[8];
    for (unsigned i = 0; i < 8; ++i) tasks[i] = O(pear_spawn(c, group, "read", 1, &path));
    pear_record_end(c); clear_error();
    for (unsigned i = 0; i < 8; ++i) text(ok(O(pear_await(c, tasks[i]))), "original\n\"text\"\\\t\xc3\xa9");
    ok(O(pear_scope_leave(c, group)));
    pear_global_set(c, "destructor", pear_object(c, "RecordingDestructor", 0, NULL, NULL, recording_destructor));
    pear_record_end(c); pear_record_end(c);
    CHECK(!pear_global(c, "destructor")); clear_error();
    ok(B("std.files.remove", path));
    PearValue *replay = B("Replay", S(record));
    PearProviderScope *scope = pear_provide(c, "std.files.Files", replay);
    text(ok(B("std.files.read", path)), "original\n\"text\"\\\t\xc3\xa9");
    err(B("std.files.read", S(".groundwork/cache/runtime/not-there")));
    CHECK(pear_as_bool(c, ok(B("std.files.exists", path))));
    CHECK(!pear_as_bool(c, ok(B("std.files.exists", S(".groundwork/cache/runtime/not-there")))));
    ok(B("std.files.mkdir", directory));
    ok(B("std.files.write", S(".groundwork/cache/runtime/capture-dir/one"), S("one")));
    CHECK(pear_length(c, ok(B("std.files.list", directory))) == 1);
    ok(B("std.files.remove", S(".groundwork/cache/runtime/capture-dir/one")));
    ok(B("std.files.remove", directory));
    for (unsigned i = 0; i < 8; ++i) text(ok(B("std.files.read", path)), "original\n\"text\"\\\t\xc3\xa9");
    CHECK(pear_as_bool(c, ok(B("std.files.exists", path))));
    CHECK(!B("std.files.read", path)); clear_error();
    pear_end_provide(c, scope);
    CHECK(!pear_as_bool(c, ok(B("std.files.exists", directory)))); /* Replay writes did not reach the OS. */
    CHECK(!remove(".groundwork/cache/runtime/capture.json"));
    pear_record_begin(c, NULL); clear_error();
    pear_record_begin(c, ".groundwork/cache/runtime/no-directory/capture"); clear_error();
    /* Save failures remain visible after task and destructor cleanup. */
    int pipefd[2]; CHECK(!pipe(pipefd)); close(pipefd[0]);
    c->shared->recording = fdopen(pipefd[1], "w"); CHECK(c->shared->recording);
    pear_record_end(c); clear_error(); CHECK(strstr(c->shared->recording_error, "save"));
    c->shared->recording_error[0] = 0;
    finish();
    start();
    pear_record_begin(c, ".groundwork/cache/runtime/unsupported.json");
    PearValue *resource = (PearValue *)ok(B("std.concurrency.lock"));
    PearValue *value = O(pear_result(1, pear_clone(c, resource)));
    record_effect(c, "Opaque", "make", 0, NULL, value); clear_error();
    pear_record_end(c); clear_error(); c->shared->recording_error[0] = 0;
    CHECK(!remove(".groundwork/cache/runtime/unsupported.json"));
    finish();
    start();
    pear_register(c, "MutableProvider.change", recording_mutation, "rm");
    PearValue *provider = O(pear_object(c, "MutableProvider", 0, NULL, NULL, NULL));
    scope = pear_provide(c, "Custom", provider);
    PearValue *list = O(pear_sequence(c, PEAR_LIST, 1, (PearValue *[]){I(1)}));
    const PearType unit = {.kind = PEAR_TYPE_UNIT}, never = {.kind = PEAR_TYPE_UNION};
    const PearType *children[] = {&unit, &never};
    const PearType result_type = {.kind = PEAR_TYPE_RESULT, .count = 2, .children = children};
    pear_record_begin(c, ".groundwork/cache/runtime/mutating.json");
    ok(O(pear_effect_call_typed(c, "Custom", "change", 1, &list, &result_type)));
    CHECK(integer(pear_index(c, list, I(0))) == 2);
    pear_record_end(c); pear_end_provide(c, scope);
    replay = B("Replay", S(".groundwork/cache/runtime/mutating.json"));
    scope = pear_provide(c, "Custom", replay);
    PearValue *original = O(pear_sequence(c, PEAR_LIST, 1, (PearValue *[]){I(1)}));
    ok(O(pear_effect_call_typed(c, "Custom", "change", 1, &original, &result_type)));
    CHECK(integer(pear_index(c, original, I(0))) == 1);
    pear_end_provide(c, scope); CHECK(!remove(".groundwork/cache/runtime/mutating.json"));
    finish();
}
static void allocation_edges(void) {
    start();
    const char *names[] = {"nested"};
    PearValue *item = S("item");
    for (long index = 0; index < 12; ++index) {
        PearValue *owned[] = {pear_int(1), pear_int(2)};
        fail_allocation = index;
        PearValue *v = pear_object_owned(c, "Allocation", 2, (const char *[]){"x", "y"}, owned, NULL);
        fail_allocation = -1; pear_drop(c, v); c->error[0] = 0;
        PearValue *keys[] = {pear_int(1)}, *values[] = {pear_int(2)};
        fail_allocation = index; v = pear_map_owned(c, 1, keys, values);
        fail_allocation = -1; pear_drop(c, v); c->error[0] = 0;
        owned[0] = pear_int(1);
        fail_allocation = index; v = pear_function(c, "f", 1, owned);
        fail_allocation = -1; pear_drop(c, v); c->error[0] = 0;
        fail_allocation = index; v = pear_function_borrowed(c, "f", 1, &item);
        fail_allocation = -1; pear_drop(c, v); c->error[0] = 0;
        char name[48]; snprintf(name, sizeof(name), "failure_%ld", index);
        fail_allocation = index; pear_global_borrow(c, name, item);
        fail_allocation = -1; c->error[0] = 0;
        fail_allocation = index; pear_register(c, name, add, "rr");
        fail_allocation = -1; c->error[0] = 0;
    }
    PearValue *set = O(pear_sequence_owned(c, PEAR_SET, 3, (PearValue *[]){pear_int(1), pear_int(1), pear_int(2)}));
    CHECK(pear_length(c, set) == 2);
    pear_set_index_owned(c, set, I(1), pear_int(1)); clear_error();
    CHECK(pear_equal(O(pear_clone(c, B("std.data.bytes", S("x")))), B("std.data.bytes", S("x"))));
    PearValue *lock = (PearValue *)ok(B("std.concurrency.lock"));
    CHECK(pear_equal(lock, O(pear_clone(c, lock))));
    destructors = 0;
    PearValue *linear = object(c, I(3));
    PearValue *closure = pear_function_borrowed(c, "borrow_linear", 1, &linear);
    pear_register(c, "borrow_linear", borrow_linear, "r");
    CHECK(integer(O(pear_invoke(c, closure, 0, NULL))) == 3);
    PearTaskGroup *group = pear_scope_enter(c);
    PearValue *task = O(pear_spawn_invoke(c, group, closure, 0, NULL));
    CHECK(integer(O(pear_await(c, task))) == 3);
    ok(O(pear_scope_leave(c, group))); pear_drop(c, closure); CHECK(!destructors);
    PearValue *box = pear_object_owned(c, "Box", 1, names, &linear, NULL);
    CHECK(pear_field_take(c, box, "nested") == linear); CHECK(pear_tag(pear_field(c, box, "nested")) == PEAR_UNIT);
    CHECK(!pear_field_take(c, box, "missing")); clear_error(); pear_drop(c, box); pear_drop(c, linear); CHECK(destructors == 1);
    CHECK(!pear_field_take(c, I(0), "x")); clear_error();
    box = O(pear_object(c, "Box", 0, NULL, NULL, NULL)); pear_freeze(box);
    CHECK(!pear_field_take(c, box, "x")); clear_error();
    char *large = malloc(10001); CHECK(large); memset(large, 'x', 10000); large[10000] = 0;
    write_fixture(".groundwork/cache/runtime/large", large); free(large);
    CHECK(pear_length(c, ok(O(read_file(c, ".groundwork/cache/runtime/large", "FileError")))) == 10000);
    err(O(read_file(c, ".groundwork/cache/runtime", "FileError")));
    fail_allocation = 1; PearValue *failed = read_file(c, ".groundwork/cache/runtime/large", "FileError");
    fail_allocation = -1; pear_drop(c, failed); clear_error(); CHECK(!remove(".groundwork/cache/runtime/large"));
    finish();
}
    static PearValue *boundary_value;
    static unsigned boundary_destructors;
    static Resource *boundary_replay;
    static void boundary_destructor(PearContext *context, PearValue *value) {
        (void)context; (void)value; ++boundary_destructors;
    }
    static PearValue *boundary_provider(PearContext *context, size_t count, PearValue *const *args) {
        (void)context; (void)args; CHECK(count == 1 || count == 2);
        PearValue *value = boundary_value; boundary_value = NULL; return value;
    }
    static PearValue *boundary_positive(PearContext *context, size_t count, PearValue *const *args) {
        CHECK(count == 1);
        CHECK(!pthread_mutex_trylock(&context->shared->mutex)); mutex_unlock(&context->shared->mutex);
        if (boundary_replay) { CHECK(!pthread_mutex_trylock(&boundary_replay->mutex)); mutex_unlock(&boundary_replay->mutex); }
        return pear_bool(pear_as_int(context, args[0]) > 0);
    }
    static PearValue *boundary_fixture(const char *effect, const char *operation, const PearType *type, const char *result) {
        char json[4096];
        snprintf(json, sizeof(json), "{\"version\":1,\"calls\":[{\"effect\":\"%s\",\"operation\":\"%s\",\"arguments\":[],\"result\":%s}]}", effect, operation, result);
        write_fixture(".groundwork/cache/runtime/typed.json", json);
        PearValue *replay = B("Replay", S(".groundwork/cache/runtime/typed.json"));
        PearProviderScope *scope = pear_provide(c, effect, replay);
        boundary_replay = replay->as.resource;
        PearValue *value = type ? pear_effect_call_typed(c, effect, operation, 0, NULL, type) : pear_effect_call(c, effect, operation, 0, NULL);
        boundary_replay = NULL; pear_end_provide(c, scope);
        return value;
    }
    static void boundary_roundtrip(const PearType *type, PearValue *value) {
        PearValue *provider = O(pear_object(c, "BoundaryProvider", 0, NULL, NULL, NULL));
        PearProviderScope *scope = pear_provide(c, "Custom", provider);
        pear_record_begin(c, ".groundwork/cache/runtime/typed.json");
        boundary_value = value;
        /* Recording must snapshot even linear arguments without cloning an owner. */
        PearValue *live = pear_effect_call_typed(c, "Custom", "get", 1, &value, type);
        CHECK(live == value && !boundary_value);
        pear_record_end(c); pear_end_provide(c, scope);
        PearValue *replay = B("Replay", S(".groundwork/cache/runtime/typed.json"));
        scope = pear_provide(c, "Custom", replay);
        PearValue *argument = value;
        if ((value->tag == PEAR_SET || value->tag == PEAR_MAP) && value->as.sequence.count == 2) {
            argument = pear_clone(c, value);
            PearValue *first = argument->as.sequence.items[0]; argument->as.sequence.items[0] = argument->as.sequence.items[1]; argument->as.sequence.items[1] = first;
            if (argument->as.sequence.keys) {
                first = argument->as.sequence.keys[0]; argument->as.sequence.keys[0] = argument->as.sequence.keys[1]; argument->as.sequence.keys[1] = first;
            }
        }
        PearValue *decoded = pear_effect_call_typed(c, "Custom", "get", 1, &argument, type);
        CHECK(decoded && decoded != live && pear_equal(decoded, live));
        CHECK(pear_tag(decoded) == pear_tag(live));
        pear_end_provide(c, scope); pear_drop(c, decoded);
        if (argument != value) pear_drop(c, argument);
        pear_drop(c, live);
    }
    static void typed_boundaries(void) {
        start(); pear_register(c, "BoundaryProvider.get", boundary_provider, "rr");
        const PearType unit = {.kind = PEAR_TYPE_UNIT}, boolean = {.kind = PEAR_TYPE_BOOL}, integer_type = {.kind = PEAR_TYPE_INT};
        const PearType nat = {.kind = PEAR_TYPE_NAT}, floating = {.kind = PEAR_TYPE_FLOAT}, string = {.kind = PEAR_TYPE_STRING};
        const PearType bytes = {.kind = PEAR_TYPE_BYTES}, never = {.kind = PEAR_TYPE_UNION};
        const PearType *nat_child[] = {&nat}, *int_child[] = {&integer_type}, *string_child[] = {&string};
        const PearType list = {.kind = PEAR_TYPE_LIST, .count = 1, .children = nat_child};
        const PearType set = {.kind = PEAR_TYPE_SET, .count = 1, .children = nat_child};
        const PearType *tuple_children[] = {&unit, &boolean, &nat, &floating, &bytes};
        const PearType tuple = {.kind = PEAR_TYPE_TUPLE, .count = 5, .children = tuple_children};
        const PearType *map_children[] = {&nat, &bytes}, *text_map_children[] = {&string, &integer_type};
        const PearType map = {.kind = PEAR_TYPE_MAP, .count = 2, .children = map_children};
        const PearType text_map = {.kind = PEAR_TYPE_MAP, .count = 2, .children = text_map_children};
        const char *object_names[] = {"number", "items"};
        const PearType *object_children[] = {&nat, &list};
        const PearType object = {.kind = PEAR_TYPE_OBJECT, .name = "example.Box", .count = 2, .children = object_children, .field_names = object_names, .destructor = boundary_destructor};
        const char *error_names[] = {"message"};
        const PearType error = {.kind = PEAR_TYPE_OBJECT, .name = "example.Error", .count = 1, .children = string_child, .field_names = error_names};
        const PearType *result_children[] = {&object, &error}, *union_children[] = {&string, &integer_type};
        const PearType result = {.kind = PEAR_TYPE_RESULT, .count = 2, .children = result_children};
        const PearType either = {.kind = PEAR_TYPE_UNION, .count = 2, .children = union_children};
        const PearType positive = {.kind = PEAR_TYPE_REFINEMENT, .name = "example.Positive", .count = 1, .children = int_child, .refinement_check = boundary_positive};
        boundary_roundtrip(&unit, pear_unit()); boundary_roundtrip(&boolean, pear_bool(1));
        boundary_roundtrip(&integer_type, pear_int(INT64_MIN)); boundary_roundtrip(&nat, pear_nat(UINT64_MAX));
        boundary_roundtrip(&floating, pear_float(42)); boundary_roundtrip(&floating, pear_float(3.5));
        boundary_roundtrip(&string, pear_string("typed", 5)); boundary_roundtrip(&bytes, pear_bytes((const uint8_t *)"\0\xff", 2));
        boundary_roundtrip(&list, pear_sequence(c, PEAR_LIST, 2, (PearValue *[]){N(1), N(2)}));
        boundary_roundtrip(&set, pear_sequence(c, PEAR_SET, 2, (PearValue *[]){N(2), N(1)}));
        boundary_roundtrip(&tuple, pear_sequence_owned(c, PEAR_TUPLE, 5, (PearValue *[]){pear_unit(), pear_bool(0), pear_nat(4), pear_float(2), pear_bytes(NULL, 0)}));
        boundary_roundtrip(&map, pear_map_owned(c, 1, (PearValue *[]){pear_nat(4)}, (PearValue *[]){pear_bytes((const uint8_t *)"x", 1)}));
        boundary_roundtrip(&map, pear_map_owned(c, 2, (PearValue *[]){pear_nat(4), pear_nat(8)},
            (PearValue *[]){pear_bytes((const uint8_t *)"x", 1), pear_bytes((const uint8_t *)"y", 1)}));
        boundary_roundtrip(&text_map, pear_map(c, 1, (PearValue *[]){S("key")}, (PearValue *[]){I(3)}));
        boundary_roundtrip(&text_map, pear_map(c, 1, (PearValue *[]){S("$map")}, (PearValue *[]){I(3)}));
        boundary_destructors = 0;
        boundary_roundtrip(&object, pear_object(c, "example.Box", 2, object_names, (PearValue *[]){N(7), O(pear_sequence(c, PEAR_LIST, 0, NULL))}, boundary_destructor));
        CHECK(boundary_destructors == 2);
        boundary_roundtrip(&result, pear_result(1, pear_object(c, "example.Box", 2, object_names, (PearValue *[]){N(7), O(pear_sequence(c, PEAR_LIST, 0, NULL))}, boundary_destructor)));
        boundary_roundtrip(&result, error_result(c, "example.Error", "no"));
        boundary_roundtrip(&either, pear_string("choice", 6)); boundary_roundtrip(&positive, pear_int(4));
        CHECK(integer(O(boundary_fixture("Custom", "get", &positive, "{\"Ok\":2}"))) == 2);
        CHECK(!boundary_fixture("Custom", "get", &positive, "{\"Ok\":-2}")); clear_error();
        CHECK(!boundary_fixture("std.files.Files", "read", NULL, "{\"Ok\":42}")); clear_error();
        CHECK(!boundary_fixture("std.files.Files", "read", NULL, "{\"Err\":{\"type\":\"std.net.NetError\",\"message\":\"wrong\"}}")); clear_error();
        CHECK(!boundary_fixture("std.files.Files", "read", NULL, "{\"Err\":{\"type\":\"FileError\",\"message\":\"short\"}}")); clear_error();
        CHECK(!boundary_fixture("std.files.Files", "read", NULL, "{\"Err\":{\"type\":\"FileError\",\"message\":42}}")); clear_error();
        CHECK(!boundary_fixture("Custom", "get", &result, "{\"Err\":{\"type\":\"FileError\",\"message\":\"short\"}}")); clear_error();
        CHECK(!boundary_fixture("std.files.Files", "read", NULL, "{\"Err\":{\"type\":\"std.files.FileError\",\"message\":42}}")); clear_error();
        CHECK(!boundary_fixture("Custom", "get", &integer_type, "{\"Err\":{\"type\":\"example.Error\",\"message\":\"unexpected\"}}")); clear_error();
        const PearType *ambiguous_children[] = {&integer_type, &nat};
        const PearType ambiguous = {.kind = PEAR_TYPE_UNION, .count = 2, .children = ambiguous_children};
        CHECK(!boundary_fixture("Custom", "get", &ambiguous, "{\"Ok\":2}")); clear_error();
        CHECK(!boundary_fixture("Custom", "get", &never, "{\"Ok\":null}")); clear_error();
        const char *invalid_objects[] = {
            "{\"Ok\":{\"type\":\"other.Box\",\"fields\":{\"number\":1,\"items\":[]}}}",
            "{\"Ok\":{\"type\":\"example.Box\",\"fields\":{\"number\":1}}}",
            "{\"Ok\":{\"type\":\"example.Box\",\"fields\":{\"number\":1,\"items\":[\"bad\"]}}}",
            "{\"Ok\":{\"type\":\"example.Box\",\"fields\":{\"number\":1,\"items\":[]},\"extra\":0}}"
        };
        unsigned before = boundary_destructors;
        for (size_t i = 0; i < sizeof(invalid_objects) / sizeof(invalid_objects[0]); ++i) {
            CHECK(!boundary_fixture("Custom", "get", &object, invalid_objects[i])); clear_error();
        }
        CHECK(before == boundary_destructors);
        const PearType *invalid_types[] = {&nat, &bytes, &bytes, &tuple, &list, &map, &map, &map, &result};
        const char *invalid_values[] = {"-1", "{\"$bytes\":[256]}", "{\"$bytes\":\"ff\"}", "[]", "[\"x\"]", "{\"$map\":3}",
            "{\"$map\":[[1]]}", "{\"$map\":[[1,{\"$bytes\":[]}],[1,{\"$bytes\":[]}]]}", "3"};
        for (size_t i = 0; i < sizeof(invalid_types) / sizeof(invalid_types[0]); ++i) {
            char envelope[512]; snprintf(envelope, sizeof(envelope), "{\"Ok\":%s}", invalid_values[i]);
            CHECK(!boundary_fixture("Custom", "get", invalid_types[i], envelope)); clear_error();
        }
        CHECK(!pear_effect_call_typed(c, "Absent", "get", 0, NULL, &integer_type)); CHECK(strstr(c->error, "no provider")); clear_error();
        CHECK(!pear_effect_call_typed(c, "Absent", "get", 0, NULL, NULL)); clear_error();
        pear_fail(c, "existing failure"); CHECK(!pear_effect_call_typed(c, "Absent", "get", 0, NULL, &unit)); clear_error();
        PearValue *provider = O(pear_object(c, "BoundaryProvider", 0, NULL, NULL, NULL));
        pear_register(c, "BoundaryProvider.get", boundary_provider, "r");
        PearProviderScope *scope = pear_provide(c, "Custom", provider);
        boundary_value = pear_object(c, "other.Box", 0, NULL, NULL, boundary_destructor);
        CHECK(!pear_effect_call_typed(c, "Custom", "get", 0, NULL, &object)); clear_error();
        CHECK(boundary_destructors == before + 1);
        PearValue *lock = (PearValue *)ok(B("std.concurrency.lock"));
        const PearType resource = {.kind = PEAR_TYPE_RESOURCE, .name = "std.concurrency.Lock"};
        boundary_value = pear_clone(c, lock);
        PearValue *live = pear_effect_call_typed(c, "Custom", "get", 0, NULL, &resource); CHECK(live); pear_drop(c, live);
        const PearType regex = {.kind = PEAR_TYPE_RESOURCE, .name = "std.regex.Regex"};
        boundary_value = pear_result_take(c, B("std.regex.compile", S("^pear$")));
        live = O(pear_effect_call_typed(c, "Custom", "get", 0, NULL, &regex));
        CHECK(pear_as_bool(c, B("std.regex.is_match", live, S("pear"))));
        boundary_value = pear_result_take(c, B("std.regex.compile", S("x")));
        CHECK(!pear_effect_call_typed(c, "Custom", "get", 0, NULL, &resource)); clear_error();
        pear_end_provide(c, scope);
        CHECK(!boundary_fixture("Custom", "get", &resource, "{\"Ok\":{}}")); clear_error();
        PearValue *allocation_object = O(pear_object(c, "example.Box", 2, object_names,
            (PearValue *[]){N(7), O(pear_sequence(c, PEAR_LIST, 1, (PearValue *[]){N(4)}))}, NULL));
        PearValue *raw_object = O(json_projection(c, allocation_object, 0));
        CHECK(typed_accepts(c, raw_object, &object, 1, 0));
        for (long failure = 0; failure < 40; ++failure) {
            unsigned destroyed = boundary_destructors;
            fail_allocation = failure;
            PearValue *decoded = typed_decode(c, raw_object, &object, 0, 1);
            fail_allocation = -1; pear_drop(c, decoded); c->error[0] = 0;
            CHECK(boundary_destructors == destroyed + (decoded != NULL));
            fail_allocation = failure;
            PearValue *projected = json_projection(c, allocation_object, 0);
            fail_allocation = -1; pear_drop(c, projected); c->error[0] = 0;
        }
        PearValue *deep = pear_unit();
        for (unsigned i = 0; i < 130; ++i) deep = pear_sequence_owned(c, PEAR_LIST, 1, &deep);
        CHECK(!json_projection(c, deep, 0)); clear_error(); pear_drop(c, deep);
        CHECK(!remove(".groundwork/cache/runtime/typed.json"));
        finish();
    }
static PearValue *custom_read_task(PearContext *context, size_t count, PearValue *const *args) {
    static const PearType string = {.kind = PEAR_TYPE_STRING}, integer_type = {.kind = PEAR_TYPE_INT};
    static const PearType *const fields[] = {&integer_type};
    static const char *const names[] = {"code"};
    static const PearType error = {.kind = PEAR_TYPE_OBJECT, .name = "test.ReadError", .count = 1,
        .children = fields, .field_names = names, .destructor = boundary_destructor};
    static const PearType *const children[] = {&string, &error};
    static const PearType result = {.kind = PEAR_TYPE_RESULT, .count = 2, .children = children};
    return pear_effect_call_typed(context, "Read", "read", count, args, &result);
}
static atomic_int fault_started;
static PearValue *fault_after_cancel(PearContext *context, size_t count, PearValue *const *args) {
    (void)count; (void)args; atomic_store(&fault_started, 1);
    while (!pear_cancelled(context)) { struct timespec delay = {0, 1000000}; nanosleep(&delay, NULL); }
    pear_fail(context, "independent child runtime fault"); return NULL;
}
static PearValue *missing_task_value(PearContext *context, size_t count, PearValue *const *args) {
    (void)context; (void)count; (void)args; return NULL;
}
static void task_fault_boundaries(void) {
    start();
    pear_register(c, "read", read_task, "r"); pear_register(c, "custom_read", custom_read_task, "r");
    pear_register(c, "cancel", cancel_task, ""); pear_register(c, "failure_linear", failure_linear, "t");
    pear_register(c, "fault_after_cancel", fault_after_cancel, "");
    pear_register(c, "missing_task_value", missing_task_value, "");
    const char *file = ".groundwork/cache/runtime/task-faults.json";
    PearValue *path = S("virtual");
    const char *recordings[] = {
        "{\"version\":1,\"calls\":[]}",
        "{\"version\":1,\"calls\":[{\"effect\":\"std.files.Files\",\"operation\":\"read\",\"arguments\":[\"virtual\"],\"result\":{\"Ok\":42}}]}",
        "{\"version\":1,\"calls\":[]}"
    };
    for (unsigned scenario = 0; scenario < 3; ++scenario) {
        write_fixture(file, recordings[scenario]);
        for (unsigned await_mode = 0; await_mode < 3; ++await_mode) {
            PearValue *replay = B("Replay", S(file));
            PearProviderScope *provider = pear_provide(c, scenario == 2 ? "Read" : "std.files.Files", replay);
            PearTaskGroup *group = pear_scope_enter(c);
            PearValue *task = pear_spawn(c, group, scenario == 2 ? "custom_read" : "read", 1, &path);
            CHECK(task);
            if (await_mode == 0) CHECK(!pear_await(c, task));
            if (await_mode == 1) CHECK(!pear_await_take(c, task));
            CHECK(!pear_scope_leave(c, group));
            CHECK(!task->as.task->outcome);
            CHECK(strstr(pear_context_error(c), scenario == 1 ? "declared type" : "no matching unused call"));
            CHECK(!strstr(pear_context_error(c), "ConcurrencyError"));
            pear_drop(c, task); pear_end_provide(c, provider); clear_error();
        }
    }
    const char *domain_recordings[] = {
        "{\"version\":1,\"calls\":[{\"effect\":\"std.files.Files\",\"operation\":\"read\",\"arguments\":[\"virtual\"],\"result\":{\"Err\":{\"type\":\"std.files.FileError\",\"fields\":{\"message\":\"recorded domain failure\"}}}}]}",
        "{\"version\":1,\"calls\":[{\"effect\":\"Read\",\"operation\":\"read\",\"arguments\":[\"virtual\"],\"result\":{\"Err\":{\"type\":\"test.ReadError\",\"fields\":{\"code\":42}}}}]}"
    };
    for (unsigned custom = 0; custom < 2; ++custom) {
        write_fixture(file, domain_recordings[custom]);
        PearValue *replay = B("Replay", S(file));
        PearProviderScope *provider = pear_provide(c, custom ? "Read" : "std.files.Files", replay);
        PearTaskGroup *group = pear_scope_enter(c);
        PearValue *task = pear_spawn(c, group, custom ? "custom_read" : "read", 1, &path);
        CHECK(task);
        PearValue *caught = pear_await_take(c, task); err(caught);
        const PearValue *payload = pear_result_value(c, caught);
        if (custom) CHECK(integer(pear_field(c, payload, "code")) == 42);
        else text(pear_field(c, payload, "message"), "recorded domain failure");
        PearValue *joined = pear_scope_leave(c, group); err(joined);
        CHECK(pear_result_value(c, joined) == payload && !pear_context_failed(c));
        pear_drop(c, caught); pear_drop(c, joined); pear_drop(c, task); pear_end_provide(c, provider);
    }
    /* A canceled sibling triggers cleanup, not a replacement typed error. */
    for (unsigned take = 0; take < 2; ++take) {
        PearTaskGroup *group = pear_scope_enter(c);
        PearValue *cancelled = pear_spawn(c, group, "cancel", 0, NULL);
        PearValue *original = pear_object_owned(c, "test.ReadError", 1, (const char *[]){"code"},
            (PearValue *[]){pear_int(42)}, boundary_destructor);
        PearValue *domain = pear_spawn(c, group, "failure_linear", 1, &original);
        CHECK(cancelled && domain); CHECK(task_join(c, domain->as.task));
        CHECK(!(take ? pear_await_take(c, cancelled) : pear_await(c, cancelled)));
        CHECK(c->cancellation_fault && pear_context_failed(c));
        PearValue *joined = pear_scope_leave(c, group); err(joined);
        CHECK(!pear_context_failed(c) && pear_result_value(c, joined) == original);
        pear_drop(c, cancelled); pear_drop(c, domain); pear_drop(c, joined);
    }
    /* Cancellation cannot mask an earlier fatal Replay fault either. */
    write_fixture(file, recordings[0]);
    PearValue *replay = B("Replay", S(file));
    PearProviderScope *provider = pear_provide(c, "std.files.Files", replay);
    PearTaskGroup *group = pear_scope_enter(c);
    PearValue *cancelled = pear_spawn(c, group, "cancel", 0, NULL);
    PearValue *failed = pear_spawn(c, group, "read", 1, &path);
    CHECK(cancelled && failed); CHECK(task_join(c, failed->as.task));
    CHECK(!pear_await(c, cancelled) && c->cancellation_fault);
    CHECK(!pear_scope_leave(c, group));
    CHECK(strstr(pear_context_error(c), "no matching unused call") && !c->cancellation_fault);
    pear_drop(c, cancelled); pear_drop(c, failed); pear_end_provide(c, provider); clear_error();
    /* Unlike cooperative cancellation, a genuine child fault stays sticky. */
    atomic_store(&fault_started, 0); group = pear_scope_enter(c);
    failed = pear_spawn(c, group, "fault_after_cancel", 0, NULL); CHECK(failed);
    while (!atomic_load(&fault_started)) { struct timespec delay = {0, 1000000}; nanosleep(&delay, NULL); }
    pear_scope_fail(c, group, error_result(c, "test.ReadError", "earlier domain failure"));
    CHECK(!pear_await(c, failed) && !c->cancellation_fault);
    CHECK(!pear_scope_leave(c, group));
    CHECK(!strcmp(pear_context_error(c), "independent child runtime fault"));
    pear_drop(c, failed); clear_error();
    group = pear_scope_enter(c); failed = pear_spawn(c, group, "missing_task_value", 0, NULL); CHECK(failed);
    CHECK(!pear_scope_leave(c, group) && !strcmp(pear_context_error(c), "task returned no value"));
    pear_drop(c, failed); clear_error();
    group = pear_scope_enter(c);
    PearValue *allocation_failure = error_result(c, "DomainError", "original");
    fail_allocation = 0; pear_scope_fail(c, group, allocation_failure); fail_allocation = -1;
    CHECK(!pear_scope_leave(c, group) && !strcmp(pear_context_error(c), "cannot retain first task failure"));
    clear_error();
    CHECK(!remove(file));
    finish();
}
static void primitive_values(void) {
    start();
    text(B("pear.runtime.convert.int_to_string", I(INT64_MIN)), "-9223372036854775808");
    text(B("pear.runtime.convert.nat_to_string", N(UINT64_MAX)), "18446744073709551615");
    CHECK(pear_as_nat(c, ok(B("pear.runtime.convert.int_to_nat", I(0)))) == 0);
    CHECK(integer(ok(B("pear.runtime.convert.nat_to_int", N(INT64_MAX)))) == INT64_MAX);
    CHECK(integer(ok(B("pear.runtime.convert.parse_int", S("-9223372036854775808")))) == INT64_MIN);
    CHECK(integer(ok(B("pear.runtime.convert.parse_int", S("+00042")))) == 42);
    CHECK(pear_as_nat(c, ok(B("pear.runtime.convert.parse_nat", S("18446744073709551615")))) == UINT64_MAX);
    const char *invalid_int[] = {"", "+", "-", " 1", "1 ", "1.0", "1_0", "0x10", "１２", "9223372036854775808", "-9223372036854775809"};
    for (size_t i = 0; i < sizeof(invalid_int) / sizeof(*invalid_int); ++i) {
        PearValue *result = B("pear.runtime.convert.parse_int", S(invalid_int[i])); err(result);
        CHECK(!strcmp(result->as.result.value->as.object.name, "std.data.DataError"));
    }
    const char *invalid_nat[] = {"-1", "+1", "18446744073709551616"};
    for (size_t i = 0; i < sizeof(invalid_nat) / sizeof(*invalid_nat); ++i)
        err(B("pear.runtime.convert.parse_nat", S(invalid_nat[i])));
    PearValue *nul = O(pear_string("12\0" "3", 4));
    err(B("pear.runtime.convert.parse_int", nul));
    err(B("pear.runtime.convert.int_to_nat", I(-1)));
    err(B("pear.runtime.convert.nat_to_int", N(UINT64_MAX)));
    CHECK(pear_as_bool(c, B("pear.runtime.string.starts_with", S("éclair"), S("é"))));
    CHECK(pear_as_bool(c, B("pear.runtime.string.ends_with", S("pear🍐"), S("🍐"))));
    CHECK(pear_as_bool(c, B("pear.runtime.string.starts_with", S(""), S(""))));
    CHECK(!pear_as_bool(c, B("pear.runtime.string.ends_with", S("x"), S("long"))));
    text(B("pear.runtime.string.trim", S(" \t\n\r\v\fÉ pear🍐 \t")), "É pear🍐");
    text(B("pear.runtime.string.trim", S(" \t\n")), "");
    text(B("pear.runtime.string.trim", S("\xc2\xa0pear\xc2\xa0")), "\xc2\xa0pear\xc2\xa0");
    text(B("pear.runtime.string.ascii_lowercase", S("É PEAR🍐")), "É pear🍐");
    text(B("pear.runtime.string.ascii_uppercase", S("é pear🍐")), "é PEAR🍐");
    const PearValue *parts = ok(B("pear.runtime.string.split", S(",é,,🍐,"), S(",")));
    CHECK(pear_length(c, parts) == 5);
    text(pear_index(c, parts, N(0)), ""); text(pear_index(c, parts, N(1)), "é");
    text(pear_index(c, parts, N(2)), ""); text(pear_index(c, parts, N(3)), "🍐");
    text(pear_index(c, parts, N(4)), "");
    parts = ok(B("pear.runtime.string.split", S(""), S(",")));
    CHECK(pear_length(c, parts) == 1); text(pear_index(c, parts, N(0)), "");
    parts = ok(B("pear.runtime.string.split", S("a🍐b🍐"), S("🍐")));
    CHECK(pear_length(c, parts) == 3); text(pear_index(c, parts, N(1)), "b");
    err(B("pear.runtime.string.split", S("pear"), S("")));
    text(ok(B("pear.runtime.string.repeated", S("é🍐"), N(3))), "é🍐é🍐é🍐");
    text(ok(B("pear.runtime.string.repeated", S("pear"), N(0))), "");
    text(ok(B("pear.runtime.string.repeated", S(""), N(UINT64_MAX))), "");
    err(B("pear.runtime.string.repeated", S("xx"), N(UINT64_MAX)));
    CHECK(pear_as_bool(c, O(pear_binary(c, "in", S("ea"), S("pear")))));
    CHECK(pear_as_bool(c, O(pear_binary(c, "in", S("🍐"), S("a🍐b")))));
    CHECK(pear_as_bool(c, O(pear_binary(c, "in", S(""), S("")))));
    CHECK(pear_as_bool(c, O(pear_binary(c, "in", S(""), S("pear")))));
    CHECK(!pear_as_bool(c, O(pear_binary(c, "in", S("pears"), S("pear")))));
    CHECK(!pear_as_bool(c, O(pear_binary(c, "in", S("z"), S("pear")))));
    CHECK(pear_as_bool(c, O(pear_binary(c, "in", O(pear_string("\0", 1)), nul))));
    PearValue *wrong = S("wrong"), *one = N(1);
    CHECK(!pear_builtin(c, "pear.runtime.convert.int_to_nat", 1, &wrong)); clear_error();
    CHECK(!pear_builtin(c, "pear.runtime.convert.unknown", 1, &wrong)); clear_error();
    CHECK(!pear_builtin(c, "pear.runtime.string.trim", 0, NULL)); clear_error();
    CHECK(!pear_builtin(c, "pear.runtime.string.starts_with", 2, (PearValue *[]){wrong, one})); clear_error();
    CHECK(!pear_builtin(c, "pear.runtime.string.repeated", 2, (PearValue *[]){wrong, wrong})); clear_error();
    CHECK(!pear_builtin(c, "pear.runtime.string.unknown", 1, &wrong)); clear_error();
    CHECK(!pear_binary(c, "in", one, wrong)); clear_error();
    fail_allocation = 0; CHECK(!pear_binary(c, "in", wrong, wrong)); fail_allocation = -1; clear_error();
    PearValue *word = S(" A,é "), *separator = S(","), *empty = S(""), *three = N(3), *negative = I(-1);
    struct { const char *name; size_t count; PearValue *args[2]; } allocations[] = {
        {"pear.runtime.string.trim", 1, {word}},
        {"pear.runtime.string.ascii_lowercase", 1, {word}},
        {"pear.runtime.string.split", 2, {word, separator}},
        {"pear.runtime.string.split", 2, {word, empty}},
        {"pear.runtime.string.repeated", 2, {word, three}},
        {"pear.runtime.convert.int_to_string", 1, {negative}},
        {"pear.runtime.convert.int_to_nat", 1, {negative}},
        {"pear.runtime.convert.parse_int", 1, {word}},
    };
    for (size_t i = 0; i < sizeof(allocations) / sizeof(*allocations); ++i) {
        for (long failure = 0; failure < 18; ++failure) {
            fail_allocation = failure;
            PearValue *result = pear_builtin(c, allocations[i].name, allocations[i].count, allocations[i].args);
            fail_allocation = -1;
            CHECK(pear_context_failed(c) ? result == NULL : result != NULL);
            pear_drop(c, result); c->error[0] = 0;
        }
    }
    finish();
}
static void temporal_values(void) {
    start();
    const int64_t minimum = INT64_C(-62167219200000), maximum = INT64_C(253402300799999);
    CHECK(integer(ok(B("std.temporal.from_parts", I(1970), I(1), I(1), I(0), I(0), I(0), I(0)))) == 0);
    CHECK(integer(ok(B("std.temporal.from_parts", I(1969), I(12), I(31), I(23), I(59), I(59), I(999)))) == -1);
    CHECK(integer(ok(B("std.temporal.from_parts", I(0), I(1), I(1), I(0), I(0), I(0), I(0)))) == minimum);
    CHECK(integer(ok(B("std.temporal.from_parts", I(9999), I(12), I(31), I(23), I(59), I(59), I(999)))) == maximum);
    const int64_t instants[] = {minimum, -1, 0, INT64_C(951827445123), maximum};
    const char *timestamps[] = {"0000-01-01T00:00:00.000Z", "1969-12-31T23:59:59.999Z",
        "1970-01-01T00:00:00.000Z", "2000-02-29T12:30:45.123Z", "9999-12-31T23:59:59.999Z"};
    for (size_t i = 0; i < sizeof(instants) / sizeof(*instants); ++i) {
        const PearValue *parts = ok(B("std.temporal.parts", I(instants[i])));
        CHECK(pear_length(c, parts) == 7);
        PearValue *fields[7];
        for (size_t j = 0; j < 7; ++j) {
            fields[j] = (PearValue *)pear_index(c, parts, N(j));
            CHECK(pear_tag(fields[j]) == PEAR_INT);
        }
        PearValue *rebuilt = O(pear_builtin(c, "std.temporal.from_parts", 7, fields));
        CHECK(integer(ok(rebuilt)) == instants[i]);
        text(ok(B("std.temporal.format", I(instants[i]))), timestamps[i]);
        CHECK(integer(ok(B("std.temporal.parse", S(timestamps[i])))) == instants[i]);
    }
    const int64_t years[] = {0, 1, 4, 100, 400, 1600, 1900, 1969, 1970, 2000, 2024, 2100, 2400, 9999};
    for (size_t i = 0; i < sizeof(years) / sizeof(*years); ++i) {
        for (int month = 1; month <= 12; ++month) {
            int64_t expected[7] = {years[i], month, temporal_month_days(years[i], month), 23, 59, 59, 999};
            int64_t milliseconds, actual[7];
            CHECK(temporal_from_components(expected, &milliseconds));
            CHECK(temporal_components(milliseconds, actual));
            CHECK(!memcmp(expected, actual, sizeof(expected)));
        }
    }
    const int64_t invalid[][7] = {
        {-1,1,1,0,0,0,0}, {10000,1,1,0,0,0,0}, {INT64_MIN,1,1,0,0,0,0},
        {INT64_MAX,1,1,0,0,0,0}, {2024,0,1,0,0,0,0}, {2024,13,1,0,0,0,0},
        {2024,1,0,0,0,0,0}, {2024,4,31,0,0,0,0}, {1900,2,29,0,0,0,0},
        {2023,2,29,0,0,0,0}, {2024,1,1,-1,0,0,0}, {2024,1,1,24,0,0,0},
        {2024,1,1,0,60,0,0}, {2024,1,1,0,0,60,0}, {2024,1,1,0,0,0,-1},
        {2024,1,1,0,0,0,1000},
    };
    for (size_t i = 0; i < sizeof(invalid) / sizeof(*invalid); ++i) {
        PearValue *fields[7];
        for (size_t j = 0; j < 7; ++j) fields[j] = I(invalid[i][j]);
        PearValue *result = O(pear_builtin(c, "std.temporal.from_parts", 7, fields)); err(result);
        CHECK(!strcmp(result->as.result.value->as.object.name, "std.temporal.TimeError"));
    }
    for (size_t i = 0; i < 4; ++i) {
        const int64_t invalid_ms[] = {INT64_MIN, minimum - 1, maximum + 1, INT64_MAX};
        err(B("std.temporal.parts", I(invalid_ms[i])));
        err(B("std.temporal.format", I(invalid_ms[i])));
    }
    PearValue *leap = B("std.temporal.parse", S("0000-02-29T00:00:00Z"));
    text(ok(B("std.temporal.format", (PearValue *)ok(leap))), "0000-02-29T00:00:00.000Z");
    err(B("std.temporal.parse", S("1900-02-29T00:00:00Z")));
    err(B("std.temporal.parse", S("2024-04-31T00:00:00Z")));
    err(B("std.temporal.parse", O(pear_string("2000-01-01T00:00:00\0Z", 20))));
    PearValue *zero = I(0), *valid = S("2000-02-29T00:00:00Z"), *bad = S("2001-02-29T00:00:00Z");
    CHECK(!pear_builtin(c, "std.temporal.from_parts", 1, &zero)); clear_error();
    CHECK(!pear_builtin(c, "std.temporal.parts", 1, &bad)); clear_error();
    struct { const char *name; PearValue *argument; } allocations[] = {
        {"std.temporal.parts", zero}, {"std.temporal.format", zero},
        {"std.temporal.parse", valid}, {"std.temporal.parse", bad},
    };
    for (size_t i = 0; i < sizeof(allocations) / sizeof(*allocations); ++i) {
        for (long failure = 0; failure < 16; ++failure) {
            fail_allocation = failure;
            PearValue *result = pear_builtin(c, allocations[i].name, 1, &allocations[i].argument);
            fail_allocation = -1;
            CHECK(pear_context_failed(c) ? result == NULL : result != NULL);
            pear_drop(c, result); c->error[0] = 0;
        }
    }
    finish();
}
#if defined(PEAR_DESKTOP) && defined(__linux__)
#include <gtk/gtk.h>

static PearValue *release_in_task(PearContext *child, size_t count, PearValue *const *args) {
    PearValue *result = pear_builtin(child, "std.desktop.close", count, args);
    int refused = result && !pear_result_is_ok(child, result);
    pear_drop(child, result);
    pear_drop(child, args[0]);
    return pear_bool(refused);
}
static void desktop_controls(void) {
    start();
    err(B("std.desktop.open", S("Invalid"), N(0), N(200)));
    PearValue *window = O(pear_result_take(c, B("std.desktop.open", S("Test"), N(420), N(300))));
    CHECK(window && !pear_is_copyable(window));
    PearWindow *w = window->as.resource->window;
    PearValue *empty = O(pear_sequence(c, PEAR_LIST, 0, NULL));
    PearValue *items = O(pear_sequence(c, PEAR_LIST, 2, (PearValue *[]){S("One"), S("Two")}));
#define ADD(parent, kind, a, b, value, list) \
    B("std.desktop.add", window, N(parent), S(kind), S("Initial"), N(a), N(b), N(value), list)
    size_t scroll = pear_as_nat(c, ok(ADD(0, "scroll", 0, 0, 0, empty)));
    size_t grid = pear_as_nat(c, ok(ADD(scroll, "grid", 4, 2, 2, empty)));
    err(ADD(scroll, "row", 0, 0, 0, empty));
    size_t field = pear_as_nat(c, ok(ADD(grid, "text_field", 0, 0, 0, empty)));
    size_t slider = pear_as_nat(c, ok(ADD(grid, "slider", 1, 10, 3, empty)));
    size_t menu = pear_as_nat(c, ok(ADD(grid, "dropdown", 0, 0, 0, items)));
    size_t check = pear_as_nat(c, ok(ADD(grid, "checkbox", 0, 0, 0, empty)));
    size_t button = pear_as_nat(c, ok(ADD(grid, "button", 0, 0, 0, empty)));
    err(ADD(button, "label", 0, 0, 0, empty));
    err(ADD(grid, "slider", 3, 3, 3, empty));
    err(ADD(grid, "dropdown", 0, 0, 2, items));
#undef ADD
    err(B("std.desktop.set_text", window, N(999), S("Unknown")));
    err(B("std.desktop.set_value", window, N(slider), N(11)));
    ok(B("std.desktop.set_value", window, N(slider), N(8)));
    CHECK(gtk_range_get_value(w->controls[slider]->widget) == 8);
    ok(B("std.desktop.set_text", window, N(field), S("Update")));
    CHECK(!strcmp(gtk_entry_get_text(w->controls[field]->widget), "Update"));
    gtk_entry_set_text(w->controls[field]->widget, "User");
    gtk_entry_set_text(w->controls[field]->widget, "Next");
    gtk_range_set_value(w->controls[slider]->widget, 5);
    gtk_combo_box_set_active(w->controls[menu]->widget, 1);
    gtk_toggle_button_set_active(w->controls[check]->widget, TRUE);
    gtk_button_clicked(w->controls[button]->widget);
    const size_t ids[] = {field, field, slider, menu, check, button};
    const int values[] = {0, 0, 5, 1, 1, 0};
    for (size_t i = 0; i < sizeof(ids) / sizeof(*ids); i++) {
        const PearValue *event = ok(B("std.desktop.next_event", window));
        CHECK(pear_as_nat(c, pear_field(c, event, "control")) == ids[i]);
        CHECK(pear_as_nat(c, pear_field(c, event, "value")) == (uint64_t)values[i]);
        text(pear_field(c, event, "text"), i == 0 ? "User" : i == 1 ? "Next" : "");
    }
    gtk_window_close(w->native);
    const PearValue *closed = ok(B("std.desktop.next_event", window));
    CHECK(pear_as_nat(c, pear_field(c, closed, "control")) == 0);
    err(B("std.desktop.set_text", window, N(field), S("Stale")));
    ok(B("std.desktop.close", window));
    err(B("std.desktop.close", window));

    PearValue *owned = pear_result_take(c, B("std.desktop.open", S("Transfer"), N(200), N(150)));
    pear_register(c, "release", release_in_task, "t");
    PearTaskGroup *group = pear_scope_enter(c);
    PearValue *task = O(pear_spawn(c, group, "release", 1, &owned));
    CHECK(pear_as_bool(c, O(pear_await(c, task))));
    ok(O(pear_scope_leave(c, group)));
    CHECK(!gtk_window_list_toplevels());
    finish();
}
#endif
static void cli_streams(void) {
    start();
    int saved = dup(STDIN_FILENO);
    FILE *input = tmpfile();
    CHECK(saved >= 0 && input);
    CHECK(fputs("\n\xff\nabc", input) >= 0);
    for (size_t i = 0; i < 70000; ++i) CHECK(fputc('z', input) != EOF);
    CHECK(fputs("\r\ntail", input) >= 0);
    rewind(input);
    CHECK(dup2(fileno(input), STDIN_FILENO) == STDIN_FILENO);
    err(B("std.cli.read_stdin", N(0)));
    err(B("std.cli.read_stdin", N(UINT64_MAX)));
    text(ok(B("std.cli.read_line")), "\n");
    err(B("std.cli.read_line"));
    const PearValue *chunk = ok(B("std.cli.read_stdin", N(3)));
    CHECK(pear_length(c, chunk) == 3 && !memcmp(chunk->as.text.bytes, "abc", 3));
    const PearValue *line = ok(B("std.cli.read_line"));
    CHECK(pear_length(c, line) == 70002 && !strcmp(line->as.text.bytes + 69999, "z\r\n"));
    text(ok(B("std.cli.read_line")), "tail");
    text(ok(B("std.cli.read_line")), "");
    CHECK(!pear_length(c, ok(B("std.cli.read_stdin", N(32)))));
    CHECK(!close(STDIN_FILENO));
    err(B("std.cli.read_stdin", N(32)));
    err(B("std.cli.read_line"));
    CHECK(dup2(saved, STDIN_FILENO) == STDIN_FILENO);
    close(saved); fclose(input);
    ok(B("std.cli.set_exit_code", N(255)));
    err(B("std.cli.set_exit_code", N(256)));
    CHECK(pear_exit_code(c) == 255);
    ok(B("std.cli.set_exit_code", N(0)));
    CHECK(!pear_exit_code(c));
    PearContext *child = child_context(c, NULL);
    CHECK(child);
    PearValue *code = N(1);
    err(O(pear_builtin(child, "std.cli.set_exit_code", 1, &code)));
    err(O(pear_builtin(child, "std.cli.read_line", 0, NULL)));
    pear_context_free(child);
    finish();
}

static void native_adapter(const char *path) {
    start();
    PearValue *input = O(pear_bytes((const uint8_t *)"a:\0b", 4));
    PearValue *name = S("TEST"), *op = S("after_colon");
    err(B("std.native.call", S("../lib"), op, input));
    err(B("std.native.call", name, O(pear_string("a\0b", 3)), input));
    CHECK(!setenv("PEAR_NATIVE_TEST", "relative.so", 1));
    err(B("std.native.call", name, op, input));
    CHECK(!setenv("PEAR_NATIVE_TEST", "/no/such/adapter", 1));
    err(B("std.native.call", name, op, input));
    CHECK(!setenv("PEAR_NATIVE_TEST", path, 1));
    const PearValue *result = ok(B("std.native.call", name, op, input));
    CHECK(pear_length(c, result) == 2 && !memcmp(result->as.text.bytes, "\0b", 2));
    CHECK(!unsetenv("PEAR_NATIVE_TEST"));
    err(B("std.native.call", name, op, O(pear_bytes(NULL, 0))));
    err(B("std.native.call", name, S("oversize"), input));
    err(B("std.native.call", name, S("twice"), input));
    err(B("std.native.call", name, S("no_reply"), input));
    CHECK(pear_length(c, ok(B("std.native.call", name, op, input))) == 2);
    finish();
}

static void terminal_io(void) {
    start();
    const char *output = ".groundwork/cache/runtime/terminal";
    pear_set_output(c, output, NULL);
    ok(B("std.terminal.write", S("Count: ")));
    text(ok(O(read_file(c, output, "FileError"))), "Count: ");
    pear_set_output(c, NULL, NULL);
    CHECK(!remove(output));

    int master = posix_openpt(O_RDWR | O_NOCTTY);
    CHECK(master >= 0 && !grantpt(master) && !unlockpt(master));
    int slave = open(ptsname(master), O_RDWR | O_NOCTTY);
    int input_fd = dup(STDIN_FILENO), output_fd = dup(STDOUT_FILENO);
    CHECK(slave >= 0 && input_fd >= 0 && output_fd >= 0);
    CHECK(dup2(slave, STDIN_FILENO) == STDIN_FILENO && dup2(slave, STDOUT_FILENO) == STDOUT_FILENO);
    struct winsize bounds = {.ws_row = 31, .ws_col = 93};
    CHECK(!ioctl(slave, TIOCSWINSZ, &bounds));
    const PearValue *size = ok(B("std.terminal.size"));
    CHECK(pear_as_nat(c, pear_field(c, size, "columns")) == 93);
    CHECK(pear_as_nat(c, pear_field(c, size, "rows")) == 31);
    struct termios before, after;
    CHECK(!tcgetattr(slave, &before));
    CHECK(write(master, "🍐q\xff\n", 7) == 7);
    text(ok(B("std.terminal.read_key")), "🍐");
    text(ok(B("std.terminal.read_key")), "q");
    err(B("std.terminal.read_key"));
    // Darwin defers canonical input processing (PENDIN) until the next input query.
    int pending;
    CHECK(!ioctl(slave, FIONREAD, &pending) && pending == 1);
    char newline;
    CHECK(read(slave, &newline, 1) == 1 && newline == '\n');
    CHECK(!tcgetattr(slave, &after));
    CHECK(before.c_lflag == after.c_lflag && before.c_iflag == after.c_iflag);
    CHECK(before.c_cc[VMIN] == after.c_cc[VMIN] && before.c_cc[VTIME] == after.c_cc[VTIME]);
    int null_fd = open("/dev/null", O_RDWR);
    CHECK(dup2(null_fd, STDIN_FILENO) == STDIN_FILENO && dup2(null_fd, STDOUT_FILENO) == STDOUT_FILENO);
    err(B("std.terminal.read_key"));
    err(B("std.terminal.size"));
    CHECK(dup2(input_fd, STDIN_FILENO) == STDIN_FILENO && dup2(output_fd, STDOUT_FILENO) == STDOUT_FILENO);
    close(input_fd); close(output_fd); close(null_fd); close(master); close(slave);
    finish();
}
/* Every allocation failure must stop the call cleanly. The sanitizers check for leaks. */
#define EDGES(name, ...) do { \
    PearValue *edge_args[] = {__VA_ARGS__}; int done = 0; \
    for (long i = 0; !done; ++i) { \
        CHECK(i < 200); fail_allocation = i; \
        PearValue *v = pear_builtin(c, name, sizeof(edge_args) / sizeof(*edge_args), edge_args); \
        done = fail_allocation >= 0; fail_allocation = -1; \
        CHECK(done ? !pear_context_failed(c) && v : pear_context_failed(c) || !v); \
        pear_drop(c, v); c->error[0] = 0; \
    } } while (0)
static char *printed(const PearValue *v) {
    static char out[512];
    FILE *stream = tmpfile(); CHECK(stream);
    print_value(stream, v); rewind(stream);
    out[fread(out, 1, sizeof(out) - 1, stream)] = 0; fclose(stream);
    return out;
}
static void secrets_and_environment(void) {
    start();
    PearValue *secret = B("std.secret.create", S("hunter2")), *same = B("std.secret.create", S("hunter2"));
    CHECK(!strcmp(printed(secret), "[redacted]"));
    CHECK(!strcmp(printed(O(pear_sequence(c, PEAR_LIST, 1, &secret))), "[[redacted]]"));
    text(B("std.secret.use", secret), "hunter2");
    CHECK(pear_equal(secret, same) && !pear_equal(secret, B("std.secret.create", S("hunter3"))));
    CHECK(!pear_equal(secret, B("std.secret.create", S("h"))));
    CHECK(!pear_equal(secret, B("std.builder.create")));
    const char *field = "key";
    PearValue *config = O(pear_object(c, "Config", 1, &field, &secret, NULL));
    CHECK(pear_equal(O(pear_with(c, config, 1, &field, &same)), config));
    secret_wipe(same->as.resource->state);
    CHECK(((Secret *)same->as.resource->state)->text[0] == 0);
    text(B("std.secret.use", secret), "hunter2");
    CHECK(!B("std.secret.use", S("x"))); clear_error();
    CHECK(!B("std.secret.create", N(1))); clear_error();
    CHECK(!B("std.secret.missing", secret)); clear_error();
    CHECK(!B("std.secret.create")); clear_error();
    text(O(pear_binary(c, "+", S("key: "), secret)), "key: [redacted]");
    text(O(pear_binary(c, "+", secret, S("!"))), "[redacted]!");
    CHECK(!pear_binary(c, "+", secret, same)); clear_error();
    CHECK(!pear_binary(c, "+", S("x"), N(1))); clear_error();
    EDGES("std.secret.create", S("value")); EDGES("std.secret.use", secret);

    CHECK(!setenv("PEAR_TEST", "a=b", 1) && !setenv("PEAR_EMPTY", "", 1) && !setenv("PEAR_BAD", "\xff", 1) && !setenv("PEAR_\xff", "x", 1));
    const PearValue *value = ok(B("std.env.get", S("PEAR_TEST")));
    CHECK(!strcmp(printed(value), "[env.PEAR_TEST]"));
    PearValue *copy = O(pear_clone(c, value));
    text(B("std.secret.use", copy), "a=b");
    copy = O(pear_clone(c, ok(B("std.env.get", S("PEAR_EMPTY")))));
    text(B("std.secret.use", copy), "");
    err(B("std.env.get", S("PEAR_BAD"))); err(B("std.env.get", S("PEAR_MISSING")));
    err(B("std.env.get", S(""))); err(B("std.env.get", S("A=B"))); err(B("std.env.get", O(pear_string("A\0B", 3))));
    PearValue *names = B("std.env.names");
    int found = 0;
    for (size_t i = 0; i < names->as.sequence.count; ++i) {
        const PearValue *name = names->as.sequence.items[i];
        CHECK(strcmp(name->as.text.bytes, "PEAR_\xff"));
        found |= !strcmp(name->as.text.bytes, "PEAR_TEST");
        CHECK(!i || strcmp(names->as.sequence.items[i - 1]->as.text.bytes, name->as.text.bytes) < 0);
    }
    CHECK(found);
    char **saved = environ, *raw[] = {"B=1", "A=1", "B=2", "=x", "junk", NULL};
    environ = raw;
    CHECK(pear_length(c, B("std.env.names")) == 2);
    EDGES("std.env.names");
    environ = saved;
    EDGES("std.env.get", S("PEAR_TEST")); EDGES("std.env.get", S("PEAR_MISSING"));
    CHECK(!B("std.env.missing", S("x"))); clear_error();
    CHECK(!B("std.env.get", N(1))); clear_error();
    finish();
}
static void builders_and_codepoints(void) {
    start();
    text(ok(B("String.from_codepoint", N(0x1f350))), "\xf0\x9f\x8d\x90");
    text(ok(B("String.from_codepoint", N(0x7f))), "\x7f"); text(ok(B("String.from_codepoint", N(0x80))), "\xc2\x80");
    text(ok(B("String.from_codepoint", N(0x7ff))), "\xdf\xbf"); text(ok(B("String.from_codepoint", N(0x800))), "\xe0\xa0\x80");
    text(ok(B("String.from_codepoint", N(0xffff))), "\xef\xbf\xbf"); text(ok(B("String.from_codepoint", N(0x10ffff))), "\xf4\x8f\xbf\xbf");
    CHECK(pear_length(c, ok(B("String.from_codepoint", N(0)))) == 1);
    err(B("String.from_codepoint", N(0xd800))); err(B("String.from_codepoint", N(0xdfff)));
    err(B("String.from_codepoint", N(0x110000))); err(B("String.from_codepoint", N(UINT64_MAX)));
    CHECK(!B("String.from_codepoint", S("x"))); clear_error();
    CHECK(!B("String.from_codepoint")); clear_error();
    EDGES("String.from_codepoint", N(65));

    /* Every Unicode scalar must survive encoding and decoding, one block at a time. */
    unsigned scalars = 0;
    for (uint64_t code = 0; code <= 0x10ffff;) {
        PearFrame *outer = f; f = pear_frame_new(c); CHECK(f);
        PearValue *list = O(pear_sequence(c, PEAR_LIST, 0, NULL));
        for (unsigned i = 0; i < 4096 && code <= 0x10ffff; ++i, ++code) {
            if (code == 0xd800) code = 0xe000;
            CHECK(append_owned(c, list, pear_nat(code))); ++scalars;
        }
        PearValue *all = O(pear_result_take(c, B("String.from_codepoints", list)));
        size_t valid;
        CHECK(utf8_count(all->as.text.bytes, all->as.text.size, &valid) && valid == pear_length(c, list));
        CHECK(pear_equal(B("String.codepoints", all), list));
        pear_frame_free(f); f = outer;
    }
    CHECK(scalars == 1112064);
    PearValue *mixed = O(pear_string("a\0\xc2\xa2\xe2\x82\xac\xf0\x9f\x8d\x90", 11));
    const uint64_t points[] = {'a', 0, 0xa2, 0x20ac, 0x1f350};
    for (size_t i = 0; i < 5; ++i) CHECK(pear_as_nat(c, ok(B("String.codepoint_at", mixed, N(i)))) == points[i]);
    CHECK(pear_as_nat(c, ok(B("String.codepoint_at", S("abc"), N(2)))) == 'c');
    err(B("String.codepoint_at", mixed, N(5))); err(B("String.codepoint_at", S(""), N(0)));
    CHECK(!B("String.codepoint_at", mixed, S("0"))); clear_error();
    CHECK(!B("String.codepoints", N(1))); clear_error();
    CHECK(!pear_length(c, B("String.codepoints", S(""))));
    PearValue *surrogate[] = {N(65), N(0xd800)}, *raw[] = {N(240), N(0), N(255)}, *wide[] = {N(256)}, *word[] = {S("x")};
#define LIST(items) O(pear_sequence(c, PEAR_LIST, sizeof(items) / sizeof(*items), items))
    err(B("String.from_codepoints", LIST(surrogate))); err(B("Bytes.from_list", LIST(wide)));
    CHECK(!memcmp(ok(B("Bytes.from_list", LIST(raw)))->as.text.bytes, "\xf0\0\xff", 4));
    CHECK(!B("Bytes.from_list", LIST(word))); clear_error();
    CHECK(!B("String.from_codepoints", LIST(word))); clear_error();
    CHECK(!B("Bytes.from_list", N(1))); clear_error();
    CHECK(!B("String.from_codepoints", N(1))); clear_error();
    EDGES("Bytes.from_list", LIST(raw)); EDGES("String.from_codepoints", LIST(raw)); EDGES("String.codepoints", mixed);

    PearValue *items = O(pear_sequence(c, PEAR_LIST, 0, NULL));
    for (int i = 0; i < 100; ++i) B("std.data.append", items, I(i));
    CHECK(pear_length(c, items) == 100 && integer(items->as.sequence.items[99]) == 99);
    B("std.data.append", items, items);
    CHECK(pear_length(c, items) == 101 && pear_length(c, items->as.sequence.items[100]) == 100);
    CHECK(!B("std.data.append", S("x"), I(1))); clear_error();

    PearValue *builder = B("std.builder.create");
    text(ok(B("std.builder.to_text", builder)), "");
    PearValue *drain_builder = B("std.builder.create");
    char exact_capacity[64];
    memset(exact_capacity, 'p', sizeof(exact_capacity));
    B("std.builder.append", drain_builder, O(pear_string(exact_capacity, sizeof(exact_capacity))));
    Builder *builder_state = drain_builder->as.resource->state;
    char *builder_bytes = builder_state->storage->bytes;
    CHECK(builder_state->size == 64 && builder_state->capacity == 64);
    fail_allocation = 0;
    CHECK(!B("std.builder.drain_bytes", drain_builder));
    fail_allocation = -1;
    c->error[0] = 0;
    CHECK(builder_state->storage && builder_state->size == 64);
    PearValue *drained = B("std.builder.drain_bytes", drain_builder);
    CHECK(pear_tag(drained) == PEAR_BYTES && drained->as.text.size == sizeof(exact_capacity));
    CHECK(drained->as.text.bytes == builder_bytes &&
        !memcmp(drained->as.text.bytes, exact_capacity, sizeof(exact_capacity)));
    CHECK(!builder_state->storage && !builder_state->size && !builder_state->capacity);
    CHECK(!pear_length(c, B("std.builder.to_bytes", drain_builder)));
    B("std.builder.append", drain_builder, S("reuse"));
    CHECK(!memcmp(drained->as.text.bytes, exact_capacity, sizeof(exact_capacity)));
    text(ok(B("std.builder.to_text", drain_builder)), "reuse");
    for (int i = 0; i < 1000; ++i) B("std.builder.append", builder, S("\xf0\x9f\x8d\x90"));
    CHECK(pear_length(c, ok(B("std.builder.to_text", builder))) == 1000);
    B("std.builder.append_bytes", builder, O(pear_bytes((const uint8_t *)"\xff", 1)));
    err(B("std.builder.to_text", builder));
    CHECK(pear_length(c, B("std.builder.to_bytes", builder)) == 4001);
    CHECK(!B("std.builder.append", builder, N(1))); clear_error();
    CHECK(!B("std.builder.append", S("x"), S("x"))); clear_error();
    CHECK(!B("std.builder.missing", builder)); clear_error();
    PearValue *append_args[] = {drain_builder, S("more")};
    atomic_int cancelled = 1;
    c->batch_cancel = &cancelled;
    CHECK(!pear_builder_op(c, PEAR_BUILDER_APPEND, 2, append_args));
    CHECK(!strcmp(pear_context_error(c), "task cancelled"));
    c->batch_cancel = NULL;
    clear_error();
    pear_freeze(drain_builder);
    CHECK(!pear_builder_op(c, PEAR_BUILDER_APPEND, 2, append_args)); clear_error();
    text(ok(B("std.builder.to_text", drain_builder)), "reuse");
    Buffer full = {.size = SIZE_MAX / 2, .capacity = SIZE_MAX / 2};
    CHECK(!buffer_append(c, &full, "xx", 2)); clear_error();
    EDGES("std.builder.create"); EDGES("std.builder.to_text", B("std.builder.create"));
    fail_allocation = 0; CHECK(!B("std.builder.append", B("std.builder.create"), S("x"))); fail_allocation = -1; c->error[0] = 0;
    finish();
}
static void buffered_stdout_writers(void) {
    start();
    FILE *out = tmpfile(), *saved = c->shared->output;
    CHECK(out);
    c->shared->output = out;
    err(B("std.stream.stdout_writer", N(0)));
    err(B("std.stream.stdout_writer", N(STD_MAX_CHUNK + 1)));
    PearValue *writer = O(pear_result_take(c, B("std.stream.stdout_writer", N(3))));
    ok(B("std.stream.write_all", writer, O(pear_bytes((const uint8_t *)"abc", 3))));
    CHECK(ftell(out) == 3);
    ok(B("std.stream.write_all", writer, O(pear_bytes((const uint8_t *)"de", 2))));
    CHECK(ftell(out) == 3);
    ok(B("std.stream.flush", writer));
    CHECK(ftell(out) == 5);
    ok(B("std.stream.finish", writer));
    err(B("std.stream.write_all", writer, O(pear_bytes((const uint8_t *)"f", 1))));
    err(B("std.stream.flush", writer));
    err(B("std.stream.finish", writer));
    CHECK(!fseek(out, 0, SEEK_SET));
    char result[6] = {0};
    CHECK(fread(result, 1, 5, out) == 5 && !memcmp(result, "abcde", 5));
    fclose(out);

    FILE *full = fopen("/dev/full", "w");
    if (full) {
        c->shared->output = full;
        writer = O(pear_result_take(c, B("std.stream.stdout_writer", N(4))));
        ok(B("std.stream.write_all", writer, O(pear_bytes((const uint8_t *)"abc", 3))));
        err(B("std.stream.flush", writer));
        err(B("std.stream.write_all", writer, O(pear_bytes((const uint8_t *)"d", 1))));
        err(B("std.stream.finish", writer));
        fclose(full);
    }
    c->shared->output = saved;
    finish();
}
static void json_values(void) {
    start();
    CHECK(integer(ok(B("std.json.parse", S("-9223372036854775808")))) == INT64_MIN);
    CHECK(integer(ok(B("std.json.parse", S("9223372036854775807")))) == INT64_MAX);
    CHECK(pear_as_nat(c, ok(B("std.json.parse", S("9223372036854775808")))) == (uint64_t)INT64_MAX + 1);
    err(B("std.json.parse", S("-9223372036854775809")));
    static const char document[] = "{\"a\":[1,-2,2.0,1e300,0.1,18446744073709551615],\"b\\n\\\"\\\\\\t\\r\\u0001\":\"\\ud83c\\udf50\",\"c\":[null,true,false,{},[]]}";
    PearValue *v = O(pear_clone(c, ok(B("std.json.parse", S(document)))));
    text(ok(B("std.json.stringify", v)),
         "{\"a\":[1,-2,2.0,1e+300,0.1,18446744073709551615],\"b\\n\\\"\\\\\\t\\r\\u0001\":\"\xf0\x9f\x8d\x90\",\"c\":[null,true,false,{},[]]}");
    CHECK(pear_equal(ok(B("std.json.parse", O(pear_clone(c, ok(B("std.json.stringify", v)))))), v));
    PearValue *a = O(pear_clone(c, ok(B("std.json.field", v, S("a")))));
#define ITEM(i) O(pear_clone(c, ok(B("std.json.item", a, N(i)))))
    CHECK(integer(ok(B("std.json.as_int", ITEM(1)))) == -2);
    CHECK(pear_as_float(c, ok(B("std.json.as_float", ITEM(0)))) == 1.0 && pear_as_float(c, ok(B("std.json.as_float", ITEM(2)))) == 2.0);
    CHECK(pear_tag(ok(B("std.json.as_float", ITEM(0)))) == PEAR_FLOAT);
    err(B("std.json.as_int", ITEM(5))); err(B("std.json.as_int", ITEM(2))); err(B("std.json.as_float", v));
    err(B("std.json.field", v, S("missing"))); err(B("std.json.field", a, S("a")));
    err(B("std.json.item", a, N(6))); err(B("std.json.item", v, N(0)));
    CHECK(!B("std.json.item", a, S("0"))); clear_error();
    text(ok(B("std.json.as_string", B("std.json.from_string", S("x")))), "x");
    CHECK(pear_as_bool(c, ok(B("std.json.as_bool", B("std.json.from_bool", O(pear_bool(1)))))));
    CHECK(pear_length(c, ok(B("std.json.as_list", B("std.json.from_list", a)))) == 6 && pear_length(c, ok(B("std.json.as_map", B("std.json.from_map", v)))) == 3);
    err(B("std.json.as_bool", v)); err(B("std.json.as_string", v)); err(B("std.json.as_list", v)); err(B("std.json.as_map", a));
    CHECK(integer(ok(B("std.json.as_int", B("std.json.from_int", N(300))))) == 300);
    text(ok(B("std.json.stringify", O(pear_clone(c, ok(B("std.json.from_float", N(3))))))), "3.0");
    PearValue *tiny = O(pear_clone(c, ok(B("std.json.parse", S("[1e-310,1e-400]")))));
    CHECK(pear_equal(ok(B("std.json.parse", O(pear_clone(c, ok(B("std.json.stringify", tiny)))))), tiny));
    ok(B("std.json.from_float", O(pear_float(1.5)))); err(B("std.json.from_float", O(pear_float(NAN)))); err(B("std.json.from_float", O(pear_float(INFINITY))));
    PearValue *kinds[] = {B("std.json.null"), O(pear_bool(0)), I(1), O(pear_float(1)), S("x"), a, v};
    const char *expected[] = {"null", "bool", "int", "float", "string", "list", "map"};
    for (size_t i = 0; i < 7; ++i) text(B("std.json.kind", kinds[i]), expected[i]);
    const char *invalid[] = {"", " ", "[1,", "{} x", "{\"a\":1,\"a\":2}", "01", "1.", "1e999", "18446744073709551616", "\"\\ud800\"", "\"\\udc00\"", "\"\\", "\"\\\"", "\"a", "\"\n\"", "nul", "[1 2]", "{1:2}"};
    for (size_t i = 0; i < sizeof(invalid) / sizeof(*invalid); ++i) err(B("std.json.parse", S(invalid[i])));
    char deep[260];
    memset(deep, '[', 129); memset(deep + 129, ']', 129); deep[258] = 0;
    err(B("std.json.parse", S(deep)));
    PearValue *nested = O(pear_sequence(c, PEAR_LIST, 0, NULL));
    for (int i = 0; i < 129; ++i) nested = O(pear_sequence(c, PEAR_LIST, 1, &nested));
    err(B("std.json.stringify", nested));
    CHECK(!B("std.json.parse", N(1))); clear_error();
    CHECK(!B("std.json.missing", v)); clear_error();
    CHECK(!B("std.json.kind")); clear_error();
    EDGES("std.json.stringify", v); EDGES("std.json.field", v, S("a")); EDGES("std.json.parse", S("[1,{\"a\":\"b\"}]"));
    finish();
}
static void json_documents(void) {
    start();
    PearValue *result = B("std.json.doc_parse", S("{\"a\":[123456789012345678901234567890,\"\\u00e9\"],\"b\":true}"));
    PearValue *doc = O(pear_result_take(c, result));
    PearValue *root = B("std.json.doc_root", doc);
    PearValue *a = O(pear_clone(c, ok(B("std.json.doc_field", doc, root, S("a")))));
    PearValue *lookup[] = {doc, root, S("a")};
    CHECK(!pear_json_lookup(c, PEAR_JSON_FIELD, 2, lookup)); clear_error();
    atomic_int cancelled = 1;
    c->batch_cancel = &cancelled;
    CHECK(!pear_json_lookup(c, PEAR_JSON_FIELD, 3, lookup));
    CHECK(!strcmp(pear_context_error(c), "task cancelled"));
    c->batch_cancel = NULL;
    clear_error();
    CHECK(pear_equal(a, ok(O(pear_json_lookup(c, PEAR_JSON_FIELD, 3, lookup)))));
    EDGES("std.json.doc_item", doc, a, N(0));
    PearValue *number = O(pear_clone(c, ok(B("std.json.doc_item", doc, a, N(0)))));
    text(ok(B("std.json.doc_number", doc, number)), "123456789012345678901234567890");
    err(B("std.json.doc_int", doc, number));
    PearValue *string = O(pear_clone(c, ok(B("std.json.doc_item", doc, a, N(1)))));
    CHECK(pear_equal(string, ok(B("std.json.doc_next", doc, number))));
    err(B("std.json.doc_next", doc, string));
    text(ok(B("std.json.doc_kind", doc, a)), "list");
    PearValue *flag = O(pear_clone(c, ok(B("std.json.doc_field", doc, root, S("b")))));
    CHECK(ok(B("std.json.doc_bool", doc, flag))->as.boolean);
    err(B("std.json.doc_bool", doc, a));
    text(ok(B("std.json.doc_string", doc, string)), "é");
    PearValue *other = O(pear_result_take(c, B("std.json.doc_parse", S("[]"))));
    PearValue *output = B("std.builder.create");
    ok(B("std.json.doc_write", output, doc, string));
    ok(B("std.json.doc_write_string", output, doc, string));
    err(B("std.json.doc_write_string", output, doc, number));
    err(B("std.json.doc_write", output, other, number));
    err(B("std.json.doc_emit", other, number));
    err(B("std.json.doc_replace", doc, number, S("1,2")));
    text(ok(B("std.json.doc_number", doc, number)), "123456789012345678901234567890");
    ok(B("std.json.doc_replace", doc, number, S("2.50e+2")));
    err(B("std.json.doc_write_string", output, doc, string));
    text(ok(B("std.builder.to_text", output)), "\"\\u00e9\"é");
    PearValue *plain = O(pear_result_take(c, B("std.json.doc_parse", S("\"pear\""))));
    PearValue *plain_root = B("std.json.doc_root", plain);
    ok(B("std.json.doc_write_string", output, plain, plain_root));
    text(ok(B("std.builder.to_text", output)), "\"\\u00e9\"épear");
    EDGES("std.json.doc_write", output, plain, plain_root);
    err(B("std.json.doc_emit", doc, number));
    PearValue *fresh = B("std.json.doc_root", doc);
    text(ok(B("std.json.doc_emit", doc, fresh)), "{\"a\":[2.50e+2,\"\\u00e9\"],\"b\":true}");
    err(B("std.json.doc_parse", S("{\"a\":1,\"\\u0061\":2}")));
    err(B("std.json.doc_parse", S("[1,]")));
    err(B("std.json.doc_parse", S("[1 2]")));
    err(B("std.json.doc_parse", S("[1, [2, 3} ]")));
    PearValue *arrays = O(pear_result_take(c, B("std.json.doc_parse", S("[ [1, 2] \t,\n [], {\"x\":3} ]"))));
    PearValue *first_array = O(pear_result_take(c, B("std.json.doc_item", arrays, B("std.json.doc_root", arrays), N(0))));
    PearValue *second_array = O(pear_result_take(c, B("std.json.doc_next", arrays, first_array)));
    PearValue *last_object = O(pear_result_take(c, B("std.json.doc_next", arrays, second_array)));
    text(ok(B("std.json.doc_emit", arrays, first_array)), "[1, 2]");
    text(ok(B("std.json.doc_emit", arrays, second_array)), "[]");
    text(ok(B("std.json.doc_emit", arrays, last_object)), "{\"x\":3}");
    err(B("std.json.doc_next", arrays, last_object));
    PearValue *payload = S("{\"a\":-0,\"other\":[{},null,false],\"\\u0061\": 2.50}");
    text(ok(B("std.json.doc_select", payload, S("a"), N(3), S("last"))), "2.50");
    text(ok(B("std.json.doc_select", payload, S("a"), N(3), S("first"))), "-0");
    err(B("std.json.doc_select", payload, S("a"), N(2), S("first")));
    err(B("std.json.doc_select", payload, S("x"), N(3), S("last")));
    err(B("std.json.doc_select", payload, S("a"), N(3), S("reject")));
    err(B("std.json.doc_select", S("{\"a\":1,\"x\":{\"b\":0,\"b\":1}}"), S("a"), N(3), S("reject")));
    err(B("std.json.doc_select", S("{\"a\":1,\"x\":\"\\ud800\"}"), S("a"), N(3), S("last")));
    PearValue *nested = O(pear_sequence(c, PEAR_LIST, 2, (PearValue *[]){S("a"), S("0")}));
    PearValue *parent = O(pear_sequence(c, PEAR_LIST, 1, (PearValue *[]){S("a")}));
    PearValue *whole_path = O(pear_sequence(c, PEAR_LIST, 0, NULL));
    PearValue *paths = O(pear_sequence(c, PEAR_LIST, 4, (PearValue *[]){nested, parent, nested, whole_path}));
    PearValue *source = S(" {\"a\": [1], \"\\u0061\": [ 2.50E+1000 ]} ");
    const PearValue *selected = ok(B("std.json.doc_paths", source, paths, N(3), S("last")));
    CHECK(pear_length(c, selected) == 4);
    text(selected->as.sequence.items[0], "2.50E+1000");
    text(selected->as.sequence.items[1], "[ 2.50E+1000 ]");
    text(selected->as.sequence.items[2], "2.50E+1000");
    text(selected->as.sequence.items[3], "{\"a\": [1], \"\\u0061\": [ 2.50E+1000 ]}");
    text(ok(B("std.json.doc_paths", source, paths, N(3), S("first")))->as.sequence.items[0], "1");
    text(ok(B("std.json.doc_paths", S("{\"a\":[],\"a\":[1]}"), paths, N(3), S("first")))->as.sequence.items[0], "");
    text(ok(B("std.json.doc_paths", S("{\"a\":[1],\"a\":null}"), paths, N(3), S("last")))->as.sequence.items[0], "");
    err(B("std.json.doc_paths", S("{\"a\":[1],\"x\":\"\\ud800\"}"), paths, N(3), S("last")));
    err(B("std.json.doc_paths", S("{\"x\":{\"b\":1,\"b\":2}}"), paths, N(3), S("reject")));
    err(B("std.json.doc_paths", S("{\"x\":[1]}"), paths, N(2), S("last")));
    err(B("std.json.doc_paths", S("[] trailing"), whole_path, N(2), S("last")));
    text(ok(B("std.json.doc_minify", source, N(3), S("last"))), "{\"a\":[1],\"\\u0061\":[2.50E+1000]}");
    err(B("std.json.doc_minify", source, N(3), S("reject")));
    err(B("std.json.doc_minify", S("[1 2]"), N(3), S("last")));
    text(ok(B("std.json.doc_minify", S(" \"🍐 \\\"\\t\" "), N(1), S("last"))), "\"🍐 \\\"\\t\"");
    EDGES("std.json.doc_paths", source, paths, N(3), S("last"));
    EDGES("std.json.doc_minify", source, N(3), S("last"));
    err(B("std.json.doc_options", payload, N(0), S("last")));
    err(B("std.json.doc_options", payload, N(129), S("first")));
    err(B("std.json.doc_options", payload, N(3), S("unknown")));
    PearValue *last = O(pear_result_take(c, B("std.json.doc_options", payload, N(3), S("last"))));
    PearValue *keys = O(pear_result_take(c, B("std.json.doc_options", S("{\"\":1,\"\\u0061\":2,\"a\":3}"), N(2), S("last"))));
    PearValue *keys_root = B("std.json.doc_root", keys);
    PearValue *empty_key = O(pear_result_take(c, B("std.json.doc_field", keys, keys_root, S(""))));
    text(ok(B("std.json.doc_emit", keys, empty_key)), "1");
    PearValue *plain_key = O(pear_result_take(c, B("std.json.doc_field", keys, keys_root, S("a"))));
    text(ok(B("std.json.doc_emit", keys, plain_key)), "3");
    PearValue *price = O(pear_clone(c, ok(B("std.json.doc_field", last, B("std.json.doc_root", last), S("a")))));
    CHECK(ok(B("std.json.doc_float", last, price))->as.floating == 2.5);
    err(B("std.json.doc_int", last, price));
    err(B("std.json.doc_replace", last, price, S("[[0]]")));
    text(ok(B("std.json.doc_number", last, price)), "2.50");
    PearValue *empty = B("std.json.parser_new");
    ok(B("std.json.parser_feed", empty, O(pear_bytes(NULL, 0)), O(pear_bool(1))));
    text(B("std.json.parser_status", empty), "eof");
    err(B("std.json.parser_finish", empty));
    PearValue *limited = O(pear_result_take(c, B("std.json.parser_options", N(1), S("first"))));
    err(B("std.json.parser_feed", limited, O(pear_bytes((const uint8_t *)"[[", 2)), O(pear_bool(0))));
    PearValue *literal = B("std.json.parser_new");
    CHECK(pear_as_nat(c, ok(B("std.json.parser_feed", literal, O(pear_bytes((const uint8_t *)"  -12 true", 10)), O(pear_bool(0))))) == 5);
    PearValue *whole = O(pear_result_take(c, B("std.json.parser_finish", literal)));
    CHECK(integer(ok(B("std.json.doc_int", whole, B("std.json.doc_root", whole)))) == -12);
    EDGES("std.json.doc_int", whole, B("std.json.doc_root", whole));
    EDGES("std.json.doc_emit", last, price);
    const char *invalid[] = {"", "1e+", "0.", "2 3", "nul", "\"unterminated", "{\"x\" 1}", "[1", "[2eX]"};
    for (size_t i = 0; i < sizeof(invalid) / sizeof(*invalid); ++i)
        err(B("std.json.doc_parse", S(invalid[i])));
    PearValue *parser = O(pear_builtin(c, "std.json.parser_new", 0, NULL));
    text(B("std.json.parser_status", parser), "need_more");
    CHECK(pear_as_nat(c, ok(B("std.json.parser_feed", parser, O(pear_bytes((const uint8_t *)"[1", 2)), O(pear_bool(0))))) == 2);
    text(B("std.json.parser_status", parser), "need_more");
    CHECK(pear_as_nat(c, ok(B("std.json.parser_feed", parser, O(pear_bytes((const uint8_t *)",2]tail", 7)), O(pear_bool(0))))) == 3);
    text(B("std.json.parser_status", parser), "ready");
    PearValue *parsed = O(pear_result_take(c, B("std.json.parser_finish", parser)));
    text(ok(B("std.json.doc_emit", parsed, B("std.json.doc_root", parsed))), "[1,2]");
    text(B("std.json.parser_status", parser), "eof");
    const char split[] = "{\"é\":\"🍐\"}";
    PearValue *chunks = O(pear_builtin(c, "std.json.parser_new", 0, NULL));
    for (size_t i = 0; i < sizeof(split) - 1; ++i) {
        PearValue *byte = O(pear_bytes((const uint8_t *)split + i, 1));
        CHECK(pear_as_nat(c, ok(B("std.json.parser_feed", chunks, byte, O(pear_bool(0))))) == 1);
    }
    PearValue *unicode = O(pear_result_take(c, B("std.json.parser_finish", chunks)));
    PearValue *unicode_root = B("std.json.doc_root", unicode);
    PearValue *fruit = O(pear_clone(c, ok(B("std.json.doc_field", unicode, unicode_root, S("é")))));
    text(ok(B("std.json.doc_string", unicode, fruit)), "🍐");
    EDGES("std.json.doc_string", unicode, fruit);
    const char duplicate[] = "{\"é\":1,\"\\u00e9\":2}";
    PearValue *bad = O(pear_builtin(c, "std.json.parser_new", 0, NULL));
    err(B("std.json.parser_feed", bad, O(pear_bytes((const uint8_t *)duplicate, sizeof(duplicate) - 1)), O(pear_bool(1))));
    text(B("std.json.parser_status", bad), "error");
    const unsigned char invalid_utf8[] = {'"', 0xff, '"'};
    bad = O(pear_builtin(c, "std.json.parser_new", 0, NULL));
    err(B("std.json.parser_feed", bad, O(pear_bytes(invalid_utf8, sizeof(invalid_utf8))), O(pear_bool(1))));
    bad = O(pear_builtin(c, "std.json.parser_new", 0, NULL));
    err(B("std.json.parser_feed", bad, O(pear_bytes((const uint8_t *)"[", 1)), O(pear_bool(1))));
    PearValue *scalar = O(pear_builtin(c, "std.json.parser_new", 0, NULL));
    ok(B("std.json.parser_feed", scalar, O(pear_bytes((const uint8_t *)"123", 3)), O(pear_bool(0))));
    text(B("std.json.parser_status", scalar), "need_more");
    CHECK(pear_as_nat(c, ok(B("std.json.parser_feed", scalar, O(pear_bytes(NULL, 0)), O(pear_bool(1))))) == 0);
    PearValue *scalar_doc = O(pear_result_take(c, B("std.json.parser_finish", scalar)));
    text(ok(B("std.json.doc_number", scalar_doc, B("std.json.doc_root", scalar_doc))), "123");
    bad = O(pear_builtin(c, "std.json.parser_new", 0, NULL));
    err(B("std.json.parser_feed", bad, O(pear_bytes((const uint8_t *)"01", 2)), O(pear_bool(1))));
    char deep[260];
    memset(deep, '[', 128); deep[128] = '0'; memset(deep + 129, ']', 128); deep[257] = 0;
    err(B("std.json.doc_parse", S(deep)));
    EDGES("std.json.doc_parse", S("{\"a\":[1,\"text\"]}"));
    EDGES("std.json.doc_field", doc, fresh, S("a"));
    EDGES("std.json.doc_field", doc, fresh, S("missing"));
    PearValue *initial = S("[1]");
    PearValue *replacement = S("[2]");
    int completed = 0;
    for (long i = 0; !completed; ++i) {
        CHECK(i < 200);
        PearValue *created = pear_builtin(c, "std.json.doc_parse", 1, &initial);
        PearValue *owner = pear_result_take(c, created);
        pear_drop(c, created);
        PearValue *position = pear_builtin(c, "std.json.doc_root", 1, &owner);
        PearValue *arguments[] = {owner, position, replacement};
        fail_allocation = i;
        PearValue *changed = pear_builtin(c, "std.json.doc_replace", 3, arguments);
        completed = fail_allocation >= 0;
        fail_allocation = -1;
        if (!completed) {
            CHECK(pear_context_failed(c));
            clear_error();
            PearValue *read_args[] = {owner, position};
            PearValue *unchanged = pear_builtin(c, "std.json.doc_emit", 2, read_args);
            text(ok(unchanged), "[1]");
            pear_drop(c, unchanged);
        }
        pear_drop(c, changed); pear_drop(c, position); pear_drop(c, owner);
    }
    finish();
}
static void file_streams(void) {
    start();
    char path[] = "/tmp/pear-stream-XXXXXX";
    int fd = mkstemp(path); CHECK(fd >= 0); close(fd);
    static const char padding[1 << 16];
    PearValue *name = S(path);
    PearValue *writer = O(pear_result_take(c, B("std.stream.writer", name)));
    ok(B("std.stream.write", writer, O(pear_bytes((const uint8_t *)"one\ntwo\n\xff\n", 10))));
    ok(B("std.stream.close", writer)); err(B("std.stream.close", writer)); err(B("std.stream.write", writer, O(pear_bytes(NULL, 0))));
    writer = O(pear_result_take(c, B("std.stream.appender", name)));
    ok(B("std.stream.write", writer, O(pear_bytes((const uint8_t *)"end", 3)))); ok(B("std.stream.close", writer));
    PearValue *reader = O(pear_result_take(c, B("std.stream.reader", name)));
    CHECK(fcntl(fileno(reader->as.resource->state), F_GETFD) & FD_CLOEXEC);
    text(ok(B("std.stream.read_line", reader)), "one\n");
    CHECK(pear_length(c, ok(B("std.stream.read", reader, N(4)))) == 4);
    err(B("std.stream.read_line", reader)); text(ok(B("std.stream.read_line", reader)), "end");
    text(ok(B("std.stream.read_line", reader)), ""); CHECK(!pear_length(c, ok(B("std.stream.read", reader, N(9)))));
    err(B("std.stream.read", reader, N(0))); err(B("std.stream.read", reader, N(UINT64_MAX)));
    CHECK(!B("std.stream.read", reader, S("x"))); clear_error();
    CHECK(!B("std.stream.write", reader, O(pear_bytes(NULL, 0)))); clear_error();
    CHECK(!B("std.stream.missing", reader)); clear_error();
    CHECK(!B("std.stream.reader", O(pear_string("a\0b", 3)))); clear_error();
    err(B("std.stream.reader", S("/missing/pear")));
    PearValue *directory = O(pear_result_take(c, B("std.stream.reader", S("/tmp"))));
    err(B("std.stream.read", directory, N(1))); err(B("std.stream.read_line", directory));
    if (!access("/dev/full", W_OK)) {
        PearValue *full = O(pear_result_take(c, B("std.stream.writer", S("/dev/full"))));
        ok(B("std.stream.write", full, O(pear_bytes((const uint8_t *)"x", 1)))); err(B("std.stream.close", full));
        full = O(pear_result_take(c, B("std.stream.writer", S("/dev/full"))));
        PearValue *large = O(pear_bytes((const uint8_t *)padding, sizeof(padding)));
        err(B("std.stream.write", full, large)); err(B("std.stream.close", full));
    }
    EDGES("std.stream.reader", name);
    reader = O(pear_result_take(c, B("std.stream.reader", name)));
    fail_allocation = 0; CHECK(!B("std.stream.read_line", reader)); fail_allocation = -1; c->error[0] = 0;
    fail_allocation = 0; CHECK(!B("std.stream.read", reader, N(4))); fail_allocation = -1; c->error[0] = 0;
    PearValue *fake = O(pear_object(c, "Fake", 0, NULL, NULL, NULL));
    PearProviderScope *scope = pear_provide(c, "Other", fake), *files = pear_provide(c, "std.files.Files", fake);
    err(B("std.stream.reader", name));
    pear_end_provide(c, files); pear_end_provide(c, scope);
    CHECK(!truncate(path, 0));
    writer = O(pear_result_take(c, B("std.stream.writer", name)));
    char *block = calloc(1, 1u << 20); CHECK(block); memset(block, 'x', 1u << 20);
    PearValue *bytes = O(pear_bytes((const uint8_t *)block, 1u << 20)); free(block);
    for (int i = 0; i < 17; ++i) ok(B("std.stream.write", writer, bytes));
    ok(B("std.stream.close", writer));
    err(B("std.stream.read_line", O(pear_result_take(c, B("std.stream.reader", name)))));
    CHECK(!unlink(path));

    FILE *out = tmpfile(), *errors = tmpfile(), *saved_out = c->shared->output, *saved_errors = c->shared->errors;
    CHECK(out && errors); c->shared->output = out; c->shared->errors = errors;
    PearContext *child = child_context(c, NULL); CHECK(child);
    PearValue *raw = O(pear_bytes((const uint8_t *)"\0\xff", 2));
    ok(O(pear_builtin(child, "std.cli.write_stdout", 1, &raw))); pear_context_free(child);
    ok(B("std.cli.write_stderr", raw)); ok(B("std.cli.write_stderr", raw));
    CHECK(ftell(out) == 2 && ftell(errors) == 4);
    CHECK(!B("std.cli.write_stdout", S("x"))); clear_error();
    fclose(out);
    if ((out = fopen("/dev/full", "w"))) { c->shared->output = out; err(B("std.cli.write_stdout", raw)); fclose(out); }
    fclose(errors); c->shared->output = saved_out; c->shared->errors = saved_errors;
    finish();
}
static size_t scan_find(const PearValue *map, const PearValue *key) {
    for (size_t i = 0; i < pear_length(c, map); ++i) if (pear_equal(map->as.sequence.keys[i], key)) return i;
    return SIZE_MAX;
}
static void map_index(void) {
    start();
    const char *names[] = {"x", "y"};
    PearValue *pair[] = {I(1), O(pear_float(2.5))}, *natural_pair[] = {N(1), O(pear_float(2.5))}, *other_pair[] = {I(2), O(pear_float(2.5))};
    PearValue *many = B("std.data.map");
    for (int i = 0; i < 20; ++i) B("std.data.put", many, I(i), I(i));
    EDGES("std.data.get", many, I(21));
    EDGES("std.data.text", B("std.data.bytes", S("valid")));
    PearValue *get_args[] = {many, I(3)};
    /* Neither a failed value clone nor a failed Result allocation is a map miss. */
    for (long i = 0; i < 2; ++i) {
        fail_allocation = i;
        CHECK(!pear_data_op(c, PEAR_DATA_GET, 2, get_args));
        fail_allocation = -1;
        CHECK(!strcmp(pear_context_error(c), "out of memory"));
        clear_error();
    }
    atomic_int cancelled = 1;
    c->batch_cancel = &cancelled;
    CHECK(!pear_data_op(c, PEAR_DATA_GET, 2, get_args));
    CHECK(!strcmp(pear_context_error(c), "task cancelled"));
    c->batch_cancel = NULL;
    clear_error();
    CHECK(integer(ok(O(pear_data_op(c, PEAR_DATA_GET, 2, get_args)))) == 3);
    PearValue *function = O(pear_function(c, "f", 1, (PearValue *[]){pear_int(1)}));
    PearValue *probes[] = {
        I(0), N(0), O(pear_float(0)), O(pear_float(-0.0)), I(-1), O(pear_float(-1)), I(7), N(7), O(pear_float(7)),
        O(pear_float(7.5)), O(pear_float(-7.5)), O(pear_float(NAN)), O(pear_float(1e300)), O(pear_float(-1e300)),
        I(INT64_MAX), N(INT64_MAX), N(UINT64_MAX), O(pear_float(0x1p64)), I(INT64_MIN), O(pear_float(-0x1p63)), O(pear_float(0x1p63)), N(UINT64_C(1) << 63),
        I((INT64_C(1) << 53) + 1), N((UINT64_C(1) << 53) + 1), O(pear_float(0x1p53)), I(INT64_C(1) << 53),
        O(pear_unit()), O(pear_bool(0)), O(pear_bool(1)), S(""), S("a"), S("pear tree"), S("pear trees"), S("été"),
        B("std.data.bytes", S("a")), B("std.data.bytes", S("pear tree")),
        O(pear_sequence(c, PEAR_TUPLE, 2, pair)), O(pear_sequence(c, PEAR_TUPLE, 2, natural_pair)), O(pear_sequence(c, PEAR_LIST, 2, pair)),
        O(pear_sequence(c, PEAR_SET, 2, pair)), O(pear_sequence(c, PEAR_SET, 2, (PearValue *[]){pair[1], pair[0]})), many,
        O(pear_object(c, "P", 2, names, pair, NULL)), O(pear_object(c, "P", 2, names, natural_pair, NULL)),
        O(pear_object(c, "P", 2, names, other_pair, NULL)), O(pear_object(c, "Q", 2, names, pair, NULL)),
        O(pear_result(1, pear_int(1))), O(pear_result(1, pear_nat(1))), O(pear_result(0, pear_int(1))), function, O(pear_clone(c, function)),
    };
    enum { PROBES = sizeof(probes) / sizeof(*probes) };
    for (int hashed = 1; hashed >= 0; --hashed) {
        CHECK(hash_available()); hash_ready = hashed;
        PearValue *map = B("std.data.map"), *order = B("std.data.list");
        for (int i = 0; i < PROBES; ++i) {
            int present = scan_find(map, probes[i]) != SIZE_MAX;
            B("std.data.put", map, probes[i], I(i));
            if (!present) append_owned(c, order, pear_clone(c, probes[i]));
        }
        CHECK(!pear_context_failed(c) && (map->as.sequence.index != NULL) == hashed);
        CHECK(pear_length(c, map) == pear_length(c, order) && pear_length(c, map) > 30);
        for (size_t i = 0; i < pear_length(c, map); ++i) {
            const PearValue *key = pear_index(c, order, N(i)), *kept = map->as.sequence.keys[i];
            CHECK(kept->tag == key->tag && (pear_equal(kept, key) || key->tag == PEAR_FLOAT || key->tag == PEAR_FUNCTION));
        }
        PearValue *copy = O(pear_clone(c, map));
        for (int i = 0; i < PROBES; ++i) {
            CHECK(map_find(map, probes[i]) == scan_find(map, probes[i]));
            CHECK(map_find(copy, probes[i]) == scan_find(copy, probes[i]));
        }
        CHECK(map_find(map, S("absent")) == SIZE_MAX);
        B("std.data.put", copy, S("absent"), I(1)); B("std.data.put", copy, I(7), S("changed"));
        CHECK(map_find(map, S("absent")) == SIZE_MAX && map_find(copy, S("absent")) == pear_length(c, map));
        text(pear_index(c, copy, O(pear_float(7))), "changed"); CHECK(integer(pear_index(c, map, I(7))) == 8);
        pear_drop(c, pear_index_take(c, copy, N(7))); CHECK(pear_index(c, copy, I(7))->tag == PEAR_UNIT);
    }
    hash_ready = 1;

    PearValue *keys[40], *values[40], *forward = B("std.data.map"), *backward = B("std.data.map");
    for (int i = 0; i < 40; ++i) { keys[i] = I(i % 25); values[i] = I(i); }
    PearValue *copied = O(pear_map(c, 40, keys, values));
    for (int i = 0; i < 40; ++i) { keys[i] = pear_nat((uint64_t)i % 25); values[i] = pear_int(i); }
    PearValue *owned = O(pear_map_owned(c, 40, keys, values));
    CHECK(pear_length(c, copied) == 25 && pear_equal(copied, owned));
    for (int i = 0; i < 25; ++i) {
        CHECK(integer(pear_index(c, copied, I(i))) == (i < 15 ? i + 25 : i));
        CHECK(integer(pear_index(c, B("std.data.keys", owned), I(i))) == i);
        B("std.data.put", forward, I(i), I(i)); B("std.data.put", backward, I(24 - i), I(24 - i));
    }
    CHECK(pear_equal(forward, backward) && !pear_equal(forward, copied));
    pear_set_index_owned(c, forward, I(25), pear_int(25)); CHECK(!pear_equal(forward, backward));

    const char *json = "{\"a\":0,\"b\":1,\"c\":2,\"d\":3,\"e\":4,\"f\":5,\"g\":6,\"h\":7,\"i\":8,\"j\":9,\"k\\n\":\"\\\"\\u00e9\\ud83c\\udf50 tail\"}";
    Json reader = {c, json, json + strlen(json), 0, 0};
    PearValue *document = O(json_value(&reader));
    CHECK(!reader.invalid && reader.p == reader.end && pear_length(c, document) == 11);
    CHECK(integer(pear_index(c, document, S("j"))) == 9);
    text(pear_index(c, document, S("k\n")), "\"é🍐 tail");
    const char *repeated = "{\"a\":0,\"b\":1,\"c\":2,\"d\":3,\"e\":4,\"f\":5,\"g\":6,\"h\":7,\"i\":8,\"j\":9,\"\\u0061\":10}";
    reader = (Json){c, repeated, repeated + strlen(repeated), 0, 0};
    pear_drop(c, json_value(&reader)); CHECK(reader.invalid);

    long failure = 0;
    for (;; ++failure) {
        PearValue *map = pear_clone(c, copied), *key = pear_int(100), *item = pear_int(1);
        fail_allocation = failure;
        while (map->as.sequence.count < 60 && !pear_context_failed(c)) {
            ++key->as.integer; pear_set_index(c, map, key, item);
        }
        PearValue *copy = pear_context_failed(c) ? NULL : pear_clone(c, map);
        int failed = fail_allocation == -1;
        fail_allocation = -1; CHECK(failed == pear_context_failed(c) && failed == !copy);
        c->error[0] = 0;
        size_t count = pear_length(c, map);
        pear_set_index(c, map, key, item); CHECK(map_find(map, key) != SIZE_MAX && pear_length(c, map) - count <= 1);
        for (size_t i = 0; i < pear_length(c, map); ++i) CHECK(map_find(map, map->as.sequence.keys[i]) == i);
        pear_drop(c, copy); pear_drop(c, key); pear_drop(c, item); pear_drop(c, map);
        if (!failed) break;
    }
    CHECK(failure > 100);
    finish();
}
static void shared_text(void) {
    start();
    PearValue *original = S("héllo wörld"), *copy = O(pear_clone(c, original)), *bytes = B("std.data.bytes", original);
    CHECK(copy != original && copy->as.text.bytes == original->as.text.bytes && bytes->as.text.bytes == original->as.text.bytes);
    CHECK(pear_length(c, copy) == 11 && pear_length(c, bytes) == 13);
    const PearValue *second = pear_index(c, original, I(1));
    text(second, "é"); text(pear_index(c, second, I(0)), "é"); CHECK(pear_index(c, copy, I(1)) == second);
    PearValue *kept = O(pear_clone(c, second));
    pear_assign(c, copy, S("other")); text(copy, "other"); text(original, "héllo wörld");
    pear_assign_owned(c, original, pear_string("gone", 4)); text(original, "gone"); text(kept, "é");
    CHECK(pear_as_nat(c, pear_index(c, bytes, I(1))) == 0xc3 && !pear_index(c, bytes, I(13))); clear_error();
    text(ok(B("std.data.text", bytes)), "héllo wörld");
    CHECK(!pear_index(c, original, I(4))); clear_error();
    CHECK(!pear_index(c, original, I(-1))); clear_error();

    PearValue *character = O(pear_clone(c, pear_index(c, original, I(0))));
    CHECK(character->frozen && !byte_nats[0].as.natural); pear_assign(c, character, S("z")); clear_error();
    PearValue *list = O(pear_sequence(c, PEAR_LIST, 1, (PearValue *[]){character}));
    thaw(list); pear_assign(c, list->as.sequence.items[0], S("zz"));
    text(pear_index(c, original, I(0)), "g"); text(character, "g");

    const char *odd[] = {"", "a", "é", "🍐", "1234567", "12345678", "123456789", "1234567é", "12345678é", "é12345678", "12345678🍐12345678中"};
    for (size_t i = 0; i < sizeof(odd) / sizeof(*odd); ++i) {
        PearValue *joined = O(pear_binary(c, "+", S(odd[i]), S("é")));
        size_t size = strlen(odd[i]), count = 0;
        for (size_t at = 0; at < size; ++count) at += utf8_width((const unsigned char *)odd[i] + at, size - at);
        CHECK(pear_length(c, S(odd[i])) == count && pear_length(c, joined) == count + 1);
        for (size_t at = 0, n = 0; n < count; ++n) {
            const PearValue *lent = pear_index(c, joined, N(n));
            size_t width = utf8_width((const unsigned char *)odd[i] + at, size - at);
            CHECK(lent->as.text.size == width && !memcmp(lent->as.text.bytes, odd[i] + at, width)); at += width;
        }
        char damaged[32]; memcpy(damaged, odd[i], size); damaged[size] = '\x80';
        CHECK(!pear_string(damaged, size + 1));
    }
    CHECK(!pear_string("12345678\xed\xa0\x80", 11) && !pear_string("12345678\xc0\xaf", 10) && !pear_string("1234567\xe2\x82", 9));
    CHECK(!text_new(PEAR_BYTES, SIZE_MAX, 0));
    PearValue *fresh = S("né");
    fail_allocation = 0; CHECK(!pear_index(c, fresh, I(1))); fail_allocation = -1;
    clear_error(); text(pear_index(c, fresh, I(1)), "é");
    finish();
}
/* macOS has no pthread_barrier_t. */
static pthread_mutex_t gate = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t gate_open = PTHREAD_COND_INITIALIZER;
static int gate_waiting;
static void wait_for_all_workers(void) {
    pthread_mutex_lock(&gate);
    if (--gate_waiting) while (gate_waiting) pthread_cond_wait(&gate_open, &gate);
    else pthread_cond_broadcast(&gate_open);
    pthread_mutex_unlock(&gate);
}
static void *clone_worker(void *shared) {
    PearContext *context = pear_context_new();
    const PearValue *value = shared;
    wait_for_all_workers();
    for (int i = 0; i < 200; ++i) {
        PearValue *copy = pear_clone(context, value), *index = pear_nat(1), *key = pear_int(i % 20);
        const PearValue *last = pear_index(context, copy, index);
        const PearValue *word = pear_index(context, last, key);
        const PearValue *mine = pear_index(context, word, index);
        const PearValue *theirs = pear_index(context, pear_index(context, pear_index(context, value, index), key), index);
        assert(mine->as.text.size == 2 && pear_equal(mine, theirs));
        PearValue *joined = pear_binary(context, "+", word, mine);
        pear_assign(context, (PearValue *)word, joined);
        assert(pear_length(context, word) == 4 && !pear_context_failed(context));
        pear_drop(context, joined); pear_drop(context, key); pear_drop(context, index); pear_drop(context, copy);
    }
    pear_context_free(context); return NULL;
}
static void shared_across_threads(void) {
    start();
    PearValue *map = B("std.data.map"), *word = S("aéz");
    for (int i = 0; i < 20; ++i) B("std.data.put", map, I(i), i % 2 ? word : S("xñy"));
    PearValue *object_value = O(pear_object(c, "Shared", 1, (const char *[]){"word"}, &word, NULL));
    PearValue *shared = O(pear_sequence(c, PEAR_LIST, 2, (PearValue *[]){object_value, map}));
    pthread_t threads[4];
    gate_waiting = 4;
    for (int i = 0; i < 4; ++i) CHECK(!pthread_create(&threads[i], NULL, clone_worker, shared));
    for (int i = 0; i < 4; ++i) CHECK(!pthread_join(threads[i], NULL));
    text(word, "aéz");
    finish();
}
static void sorting(void) {
    start();
    uint32_t seed = 1;
    for (int count = 0; count < 70; ++count) {
        PearValue *list = B("std.data.list");
        /* Int 3 and Float 3.0 are equal but distinguishable, so order among them shows stability. */
        for (int i = 0; i < count; ++i) {
            seed = seed * 1103515245 + 12345;
            int n = (int)(seed >> 16) % 6;
            append_owned(c, list, seed >> 30 & 1 ? pear_float(n) : pear_int(n));
        }
        PearValue *sorted = B("std.data.sort", list), *expected = B("std.data.list");
        for (int n = 0; n < 6; ++n) for (int i = 0; i < count; ++i)
            if (pear_equal(list->as.sequence.items[i], I(n))) append_owned(c, expected, pear_clone(c, list->as.sequence.items[i]));
        CHECK(pear_equal(sorted, expected) && pear_length(c, sorted) == (size_t)count);
        for (int i = 0; i < count; ++i) CHECK(sorted->as.sequence.items[i]->tag == expected->as.sequence.items[i]->tag);
        for (int bad = 0; count > 1 && bad < count; ++bad) {
            PearValue *broken = pear_clone(c, list);
            pear_drop(c, broken->as.sequence.items[bad]);
            broken->as.sequence.items[bad] = bad % 2 ? pear_float(NAN) : pear_string("text", 4);
            CHECK(!pear_builtin(c, "std.data.sort", 1, &broken));
            CHECK(!strcmp(pear_context_error(c), "sort requires ordered elements")); clear_error(); pear_drop(c, broken);
        }
    }
    CHECK(pear_length(c, B("std.data.sort", O(pear_sequence(c, PEAR_LIST, 1, (PearValue *[]){O(pear_float(NAN))})))) == 1);
    PearValue *pair = O(pear_sequence(c, PEAR_LIST, 2, (PearValue *[]){I(2), I(1)}));
    for (long failure = 0;; ++failure) {
        fail_allocation = failure; PearValue *sorted = pear_builtin(c, "std.data.sort", 1, &pair);
        int failed = fail_allocation == -1; fail_allocation = -1;
        CHECK(failed == !sorted && failed == pear_context_failed(c)); c->error[0] = 0; pear_drop(c, sorted);
        if (!failed) { CHECK(failure > 4); break; }
    }
    finish();
}
static void container_growth(void) {
    start(); destructors = 0;
    PearValue *items[30], *list = B("std.data.list");
    for (int i = 0; i < 30; ++i) { items[i] = pear_int(i % 12); append_owned(c, list, pear_int(i)); }
    CHECK(pear_length(c, list) == 30 && integer(pear_index(c, list, I(29))) == 29);
    PearValue *copied = O(pear_sequence(c, PEAR_SET, 30, items)), *owned = O(pear_sequence_owned(c, PEAR_SET, 30, items));
    CHECK(pear_length(c, copied) == 12 && pear_equal(copied, owned) && pear_equal(O(pear_clone(c, owned)), copied));
    for (int i = 0; i < 12; ++i) CHECK(integer(owned->as.sequence.items[i]) == i);
    PearValue *bounds[] = {I(0), I(6)};
    for (long failure = 0;; ++failure) {
        fail_allocation = failure; PearValue *range = pear_builtin(c, "std.data.range", 2, bounds);
        int failed = fail_allocation == -1; fail_allocation = -1;
        CHECK(failed == !range && failed == pear_context_failed(c)); c->error[0] = 0; pear_drop(c, range);
        if (!failed) { CHECK(failure > 6); break; }
    }
    PearValue *huge = B("std.data.list");
    CHECK(!reserve(c, huge, SIZE_MAX / sizeof(PearValue *) + 1)); clear_error();
    CHECK(!index_new(SIZE_MAX / 2));

    PearValue *linear = object(c, I(1)), *moved = linear;
    PearValue *deep = pear_sequence_owned(c, PEAR_LIST, 1, &moved);
    for (int i = 0; i < 5; ++i) { PearValue *inner = i % 2 ? pear_result(1, deep) : deep; deep = pear_sequence_owned(c, PEAR_LIST, 2, (PearValue *[]){pear_string("before", 6), inner}); }
    CHECK(!pear_clone(c, deep)); CHECK(!strcmp(pear_context_error(c), "linear value requires ownership transfer")); clear_error();
    CHECK(!destructors);
    PearValue *closure = pear_function(c, "f", 2, (PearValue *[]){pear_int(1), pear_int(2)});
    pear_drop(c, closure->as.function.captures[1]); closure->as.function.captures[1] = deep;
    CHECK(noncopyable(closure) && !pear_clone(c, closure)); clear_error(); CHECK(!destructors);
    pear_drop(c, closure); CHECK(destructors == 1);

    PearFrame *frame = pear_frame_new(c);
    for (int i = 0; i < 40; ++i) CHECK(pear_frame_track(frame, items[0] = pear_int(i)));
    CHECK(pear_frame_track(frame, items[0]) == items[0] && frame->count == 40);
    pear_drop(c, pear_frame_take(frame, frame->values[3])); CHECK(frame->count == 39 && integer(frame->values[3]) == 4);
    pear_frame_free(frame);
    /* Repeated empty loop scopes must not allocate, even after a spill. */
    fail_allocation = 0;
    frame = pear_frame_new(c);
    CHECK(frame && frame->count == 0 && frame->values == frame->local);
    CHECK(!pear_frame_new(c)); clear_error();
    fail_allocation = -1;
    pear_frame_free(frame);
    finish();
}
#ifdef PEAR_UI_RUNTIME_TEST
void runtime_ui_ownership(void);
#include "../ui/tests/bindings.c"
#endif
#if defined(PEAR_ASYNC) && !defined(__wasm__)
#include "waits.c"

typedef struct {
    int step;
    PearValue *task, *other, *outcome, *local;
    PearTaskGroup *group;
    PearFrame *owners;
    PearScalar pair[2];
    PearProviderScope *provider;
} TestCall;

static atomic_int timer_parked, lock_parked, frame_releases;
static int timed_lock(PearContext *ctx, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    TestCall *saved = frame;
    CHECK(count == 2);
    PearValue *status = NULL;
    if (!saved->step) {
        if (!pear_poll_builtin(ctx, "std.concurrency.acquire", 1, args, &status)) return 0;
        if (!status) return 1;
        CHECK(pear_result_is_ok(ctx, status)); pear_drop(ctx, status);
        CHECK(pear_poll_builtin(ctx, "std.concurrency.acquire", 1, args, &status));
        CHECK(!pear_result_is_ok(ctx, status)); pear_drop(ctx, status);
        saved->pair[0] = pear_scalar_nat(40);
        saved->pair[1] = pear_scalar_nat(2);
        saved->step = 1;
    }
    if (!pear_poll_builtin(ctx, "std.temporal.sleep", 1, args + 1, &status)) {
        atomic_store(&timer_parked, 1); return 0;
    }
    if (!status) return 1;
    CHECK(pear_result_is_ok(ctx, status)); pear_drop(ctx, status);
    CHECK(pear_poll_builtin(ctx, "std.concurrency.release", 1, args, &status));
    CHECK(pear_result_is_ok(ctx, status)); pear_drop(ctx, status);
    PearScalar sum;
    pear_ir_operate_scalar(ctx, PEAR_ADD, &saved->pair[0], &saved->pair[1], &sum);
    *out = pear_ir_box(&sum);
    return 1;
}
static void release_test_call(PearContext *ctx, void *frame) {
    (void)ctx; (void)frame;
    atomic_fetch_add(&frame_releases, 1);
}
static void register_timed(PearContext *ctx) {
    pear_register_async(ctx, "timed", sizeof(TestCall), timed_lock, release_test_call);
}
static PearFunction resolve_test_task(PearContext *ctx, const char *name, void *data) {
    if (strcmp(name, "$async:timed")) return resolver(ctx, name, data);
    void (*install)(PearContext *) = register_timed;
    PearFunction function;
    memcpy(&function, &install, sizeof(function));
    return function;
}
static int nested_call(PearContext *ctx, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    TestCall *saved = frame;
    CHECK(count == 3);
    if (!saved->step) {
        saved->owners = pear_frame_new(ctx);
        saved->group = pear_scope_enter(ctx);
        saved->task = pear_frame_track(saved->owners, pear_async(ctx, saved->group, "timed", 2, args));
        saved->other = pear_frame_track(saved->owners, pear_spawn(ctx, saved->group, "add", 2, args + 1));
        saved->step = 1;
    }
    if (saved->step == 1) {
        if (!pear_poll_await_take(ctx, saved->task, &saved->local)) return 0;
        pear_frame_track(saved->owners, saved->local);
        saved->step = 2;
    }
    if (saved->step == 2) {
        if (!pear_poll_builtin(ctx, "std.concurrency.join", 1, &saved->other, &saved->outcome)) return 0;
        pear_frame_track(saved->owners, saved->outcome);
        saved->step = 3;
    }
    if (saved->step == 3) {
        PearValue *result;
        if (!pear_poll_scope_leave(ctx, saved->group, &result)) return 0;
        CHECK(pear_result_is_ok(ctx, result)); pear_drop(ctx, result);
        saved->task = pear_frame_track(saved->owners, pear_function(ctx, "lazy", 0, NULL));
        saved->step = 4;
    }
    if (saved->step == 4) {
        PearValue *params[] = {saved->local, (PearValue *)pear_result_value(ctx, saved->outcome)};
        if (!pear_poll_invoke(ctx, saved->task, 2, params, &saved->local)) return 0;
        saved->step = 5;
    }
    if (!pear_poll_frame_free(ctx, saved->owners)) return 0;
    *out = saved->local;
    return 1;
}
static int read_replay(PearContext *ctx, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    (void)frame;
    return pear_poll_effect_call(ctx, "std.files.Files", "read", count, args, out);
}
static int count_down(PearContext *ctx, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    TestCall *saved = frame;
    CHECK(count == 1);
    uint64_t n = pear_as_nat(ctx, args[0]);
    if (!n) { *out = pear_nat(17); return 1; }
    if (!saved->local) saved->local = pear_nat(n - 1);
    if (!pear_poll_call(ctx, "down", 1, &saved->local, out)) return 0;
    pear_drop(ctx, saved->local);
    return 1;
}
static int locked_failure(PearContext *ctx, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    TestCall *saved = frame;
    CHECK(count == 2);
    if (!saved->step) {
        PearValue *status;
        if (!pear_poll_builtin(ctx, "std.concurrency.acquire", 1, args, &status)) {
            atomic_store(&lock_parked, 1);
            return 0;
        }
        if (status) {
            pear_drop(ctx, status);
            *out = pear_result(0, pear_clone(ctx, args[1]));
            return 1;
        }
        saved->local = object(ctx, args[1]);
        saved->step = 1;
    }
    /* Cancellation woke the lock waiter. Its destructor still has to run. */
    return pear_poll_drop(ctx, saved->local);
}
static int wait_for_child(PearContext *ctx, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    TestCall *saved = frame;
    if (!saved->task) {
        saved->group = pear_scope_enter(ctx);
        saved->task = pear_async(ctx, saved->group, "locked_failure", count, args);
    }
    if (!pear_poll_await(ctx, saved->task, out)) return 0;
    pear_drop(ctx, saved->task);
    return 1;
}
static int update_record(PearContext *ctx, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    TestCall *s = frame;
    CHECK(count == 2);
    if (s->step == 0) {
        s->owners = pear_frame_new(ctx);
        s->group = pear_scope_enter(ctx);
        s->local = pear_frame_track(s->owners, pear_sequence(ctx, PEAR_LIST, 2, args));
        s->other = pear_frame_track(s->owners, pear_object(ctx, "Record", 1, (const char *[]){"score"}, args, NULL));
        s->provider = pear_provide(ctx, "Scores", s->other);
        s->pair[0] = pear_scalar_nat(1);
        PearValue *cell = (PearValue *)pear_field(ctx, s->other, "score");
        CHECK(pear_poll_assign(ctx, cell, args[1]));
        CHECK(pear_poll_assign_owned(ctx, cell, pear_int(3)));
        CHECK(pear_poll_set_index(ctx, s->local, args[0], cell));
        CHECK(pear_poll_set_index_owned(ctx, s->local, args[0], pear_int(4)));
        CHECK(pear_poll_set_index_at(ctx, s->local, &s->pair[0], pear_int(5)));
        CHECK(pear_poll_set_field(ctx, s->other, "score", pear_item(ctx, s->local, 0)));
        CHECK(pear_poll_set_field_owned(ctx, s->other, "score",
            pear_binary(ctx, "+", pear_field(ctx, s->other, "score"), pear_item(ctx, s->local, 1))));
        CHECK(pear_poll_end_provide(ctx, s->provider));
        s->outcome = pear_clone(ctx, pear_field(ctx, s->other, "score"));
        s->step = 1;
    }
    if (s->step == 1) {
        if (!pear_poll_global_set(ctx, "score", s->outcome)) return 0;
        s->outcome = pear_result(0, pear_clone(ctx, pear_global(ctx, "score")));
        s->step = 2;
    }
    if (s->step == 2) {
        if (!pear_poll_scope_fail(ctx, s->group, s->outcome)) return 0;
        s->step = 3;
    }
    if (!pear_poll_frame_free(ctx, s->owners)) return 0;
    *out = pear_unit();
    return 1;
}
static void async_error_order(PearValue *lock) {
    pear_register(c, "locked_failure", NULL, "rr");
    pear_register_async(c, "locked_failure", sizeof(TestCall), locked_failure, NULL);
    pear_register(c, "wait_parent", NULL, "rr");
    pear_register_async(c, "wait_parent", sizeof(TestCall), wait_for_child, NULL);
    PearValue *args[] = {lock, I(10)};
    for (int cancel = 0; cancel < 2; ++cancel) {
        PearTaskGroup *group = pear_scope_enter(c);
        ok(B("std.concurrency.acquire", lock));
        atomic_store(&lock_parked, 0);
        const char *name = cancel ? "wait_parent" : "locked_failure";
        PearValue *first = O(pear_async(c, group, name, 2, args));
        while (!atomic_load(&lock_parked)) sched_yield();
        PearValue *payload = pear_int(20);
        PearValue *second = O(pear_async(c, group, "failure", 1, &payload));
        CHECK(task_join(c, second->as.task));
        CHECK(!pear_cancelled(c));
        if (cancel) {
            unsigned before = destructors;
            pear_scope_fail(c, group, pear_await_take(c, second));
            CHECK(!pear_await(c, first) && c->cancellation_fault);
            CHECK(destructors == before + 1);
        } else ok(B("std.concurrency.release", lock));
        PearValue *failure = O(pear_scope_leave(c, group));
        CHECK(integer(pear_result_value(c, failure)) == 20);
        if (cancel) ok(B("std.concurrency.release", lock));
    }
}
static int sleep_call(PearContext *ctx, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    (void)frame;
    return pear_poll_builtin(ctx, "std.temporal.sleep", count, args, out);
}
static int consume_box(PearContext *ctx, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    (void)frame;
    CHECK(count == 1);
    if (!pear_poll_drop(ctx, args[0])) return 0;
    *out = pear_unit();
    return 1;
}
static int cleanup_log(PearContext *ctx, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    (void)frame;
    return pear_poll_builtin(ctx, "log", count, args, out);
}
static atomic_uint contenders, acquired;
static void lock_from_destructor(PearContext *ctx, PearValue *owner) {
    (void)owner;
    PearValue *lock = pear_global(ctx, "cleanup_gate");
    atomic_fetch_add(&contenders, 1);
    PearValue *status = pear_builtin(ctx, "std.concurrency.acquire", 1, &lock);
    CHECK(pear_result_is_ok(ctx, status));
    pear_drop(ctx, status);
    atomic_fetch_add(&acquired, 1);
    status = pear_builtin(ctx, "std.concurrency.release", 1, &lock);
    CHECK(pear_result_is_ok(ctx, status));
    pear_drop(ctx, status);
}
static int log_under_lock(PearContext *ctx, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    TestCall *s = frame;
    CHECK(count == 2);
    if (!s->step) {
        PearValue *status;
        CHECK(pear_poll_builtin(ctx, "std.concurrency.acquire", 1, args, &status));
        CHECK(pear_result_is_ok(ctx, status));
        pear_drop(ctx, status);
        s->step = 1;
        atomic_store(&lock_parked, 1);
    }
    /* The holder waits for a child that needs a helper. None of the four
     * blocked destructors is an ancestor of that child. */
    while (atomic_load(&contenders) < 4) if (!pear_budget(ctx)) return 0;
    if (!s->task) {
        s->group = pear_scope_enter(ctx);
        s->task = pear_async(ctx, s->group, "cleanup_log", 1, args + 1);
        CHECK(s->task);
    }
    PearValue *logged;
    if (!pear_poll_await_take(ctx, s->task, &logged)) return 0;
    CHECK(logged && pear_tag(logged) == PEAR_UNIT);
    pear_drop(ctx, logged);
    pear_drop(ctx, s->task);
    return pear_poll_builtin(ctx, "std.concurrency.release", 1, args, out);
}
static void cleanup_lock_owner(PearValue *lock) {
    const char *path = ".groundwork/cache/runtime/lock-owner.log";
    pear_set_output(c, path, NULL);
    pear_global_set(c, "cleanup_gate", pear_clone(c, lock));
    pear_register(c, "log_under_lock", NULL, "rr");
    pear_register_async(c, "log_under_lock", sizeof(TestCall), log_under_lock, NULL);
    PearTaskGroup *group = pear_scope_enter(c);
    atomic_store(&lock_parked, 0);
    PearValue *args[] = {lock, S("released")};
    PearValue *holder = O(pear_async(c, group, "log_under_lock", 2, args));
    while (!atomic_load(&lock_parked)) sched_yield();
    for (unsigned i = 0; i < 4; ++i) {
        PearValue *owner = pear_object(c, "Owner", 0, NULL, NULL, lock_from_destructor);
        CHECK(O(pear_async(c, group, "consume", 1, &owner)));
    }
    ok(O(pear_await_take(c, holder)));
    ok(O(pear_scope_leave(c, group)));
    CHECK(atomic_load(&acquired) == 4);
    pear_set_output(c, NULL, NULL);
    text(ok(B("std.files.read", S(path))), "released\n");
    CHECK(!remove(path));
}
static int cleanup_waiting;
static void join_from_destructor(PearContext *ctx, PearValue *owner) {
    /* Hold all four helpers before any destructor can request more work. */
    wait_for_all_workers();
    PearTaskGroup *group = pear_scope_enter(ctx);
    PearValue *message = (PearValue *)pear_field(ctx, owner, "message");
    PearValue *task = pear_async(ctx, group, "cleanup_log", 1, &message);
    CHECK(task);
    pthread_mutex_lock(&gate);
    if (++cleanup_waiting == 4) pthread_cond_broadcast(&gate_open);
    while (cleanup_waiting <= 4) pthread_cond_wait(&gate_open, &gate);
    pthread_mutex_unlock(&gate);
    if (pear_as_bool(ctx, pear_field(ctx, owner, "await"))) {
        PearValue *result = pear_await_take(ctx, task);
        CHECK(result && pear_tag(result) == PEAR_UNIT);
        pear_drop(ctx, result);
    }
    pear_drop(ctx, task);
    PearValue *joined = pear_scope_leave(ctx, group);
    CHECK(pear_result_is_ok(ctx, joined));
    pear_drop(ctx, joined);
}
static void nested_cleanup(void) {
    const char *path = ".groundwork/cache/runtime/nested-cleanup.log";
    pear_set_output(c, path, NULL);
    pear_register(c, "cleanup_log", NULL, "r");
    pear_register_async(c, "cleanup_log", 0, cleanup_log, NULL);
    for (int cancel = 0; cancel < 2; ++cancel) {
        PearTaskGroup *group = pear_scope_enter(c);
        gate_waiting = 4;
        cleanup_waiting = 0;
        for (unsigned i = 0; i < 4; ++i) {
            PearValue *owner = pear_object_owned(c, "Owner", 2, (const char *[]){"message", "await"},
                (PearValue *[]){pear_string("done", 4), pear_bool(i % 2)}, join_from_destructor);
            CHECK(O(pear_async(c, group, "consume", 1, &owner)));
        }
        pthread_mutex_lock(&gate);
        while (cleanup_waiting != 4) pthread_cond_wait(&gate_open, &gate);
        if (cancel) pear_scope_fail(c, group, pear_result(0, pear_int(91)));
        ++cleanup_waiting;
        pthread_cond_broadcast(&gate_open);
        pthread_mutex_unlock(&gate);
        PearValue *joined = O(pear_scope_leave(c, group));
        if (cancel) CHECK(integer(pear_result_value(c, joined)) == 91);
        else ok(joined);
    }
    pear_set_output(c, NULL, NULL);
    text(ok(B("std.files.read", S(path))), "done\ndone\ndone\ndone\ndone\ndone\ndone\ndone\n");
    CHECK(!remove(path));
}
static atomic_uint chain_entered, chain_left;
static void cleanup_chain(PearContext *ctx, PearValue *owner) {
    atomic_fetch_add(&chain_entered, 1);
    uint64_t depth = pear_as_nat(ctx, pear_field(ctx, owner, "depth"));
    PearTaskGroup *group = depth ? pear_scope_enter(ctx) : NULL;
    if (group) {
        PearValue *next = pear_object_owned(ctx, "Owner", 1, (const char *[]){"depth"},
            (PearValue *[]){pear_nat(depth - 1)}, cleanup_chain);
        pear_drop(ctx, pear_async(ctx, group, "consume", 1, &next));
        pear_drop(ctx, pear_scope_leave(ctx, group));
    }
    atomic_fetch_add(&chain_left, 1);
}
static PearValue *recursive_cleanup(unsigned depth) {
    atomic_store(&chain_entered, 0);
    atomic_store(&chain_left, 0);
    PearTaskGroup *group = pear_scope_enter(c);
    PearValue *owner = pear_object_owned(c, "Owner", 1, (const char *[]){"depth"},
        (PearValue *[]){pear_nat(depth)}, cleanup_chain);
    pear_drop(c, pear_async(c, group, "consume", 1, &owner));
    PearValue *joined = pear_scope_leave(c, group);
    CHECK(atomic_load(&chain_entered) == atomic_load(&chain_left));
    return joined;
}
static atomic_int child_returning;
static PearValue *child_error(PearContext *ctx, size_t count, PearValue *const *args) {
    CHECK(count == 1);
    PearValue *result = pear_result(0, object(ctx, args[0]));
    atomic_store(&child_returning, 1);
    return result;
}
static int body_error(PearContext *ctx, void *frame, size_t count, PearValue *const *args, PearValue **out) {
    TestCall *saved = frame;
    if (!saved->task) {
        saved->group = pear_scope_enter(ctx);
        saved->task = pear_async(ctx, saved->group, "child_error", count, args);
        CHECK(saved->task);
    }
    /* Give the child a turn even when this loop occupies the only worker. */
    while (!atomic_load(&child_returning)) if (!pear_budget(ctx)) return 0;
    if (!pear_poll_drop(ctx, saved->task)) return 0;
    *out = pear_result(0, pear_int(73));
    return 1;
}
static void async_registration_failures(void) {
    pear_register(c, "sleep", NULL, "r");
    pear_register_async(c, "sleep", 0, sleep_call, NULL);
    PearTaskGroup *group = pear_scope_enter(c);
    const char *errors[] = {"time is out of range", "cannot register timer"};
    for (int retry = 0; retry < 2; ++retry) {
        uint64_t millis = retry ? 60000 : UINT64_MAX;
        PearValue *duration = N(millis);
        atomic_store(&reject_wait, retry);
        PearValue *task = O(pear_async(c, group, "sleep", 1, &duration));
        PearValue *result = O(pear_await_take(c, task));
        err(result);
        text(pear_field(c, pear_result_value(c, result), "message"), errors[retry]);
    }
    ok(O(pear_scope_leave(c, group)));

    /* A transfer stays consumed even if launch, resolution, or cleanup fails. */
    pear_register(c, "consume", NULL, "t");
    pear_register_async(c, "consume", 0, consume_box, NULL);
    /* An ordinary close must deliver EOF even if helpers are unavailable. */
    int peers[2];
    CHECK(!socketpair(AF_UNIX, SOCK_STREAM, 0, peers));
    PearValue *peer = pear_result_take(c, O(tcp_socket(c, peers[0], 0)));
    group = pear_scope_enter(c);
    atomic_store(&reject_block, 1);
    CHECK(O(pear_async(c, group, "consume", 1, &peer)));
    ok(O(pear_scope_leave(c, group)));
    atomic_store(&reject_block, 0);
    char byte;
    CHECK(recv(peers[1], &byte, 1, MSG_DONTWAIT) == 0);
    CHECK(!close(peers[1]));

    pear_register(c, "missing", NULL, "t");
    pear_register_async(c, "missing", 0, NULL, NULL);
    const char *failures[] = {"cannot start the task scheduler or worker",
        "resumable function is not available", "cannot register task cleanup"};
    for (int failure = 0; failure < 3; ++failure) {
        group = pear_scope_enter(c);
        PearValue *owner = object(c, I(1));
        unsigned before = destructors;
        atomic_store(&reject_start, failure == 0);
        atomic_store(&reject_block, failure == 2);
        const char *name = failure == 1 ? "missing" : "consume";
        PearValue *task = pear_async(c, group, name, 1, &owner);
        CHECK((task != NULL) == (failure != 0));
        CHECK(!pear_scope_leave(c, group));
        CHECK(!strcmp(pear_context_error(c), failures[failure]) && destructors == before + 1);
        pear_drop(c, task);
        clear_error();
    }
}
static void async_tasks(void) {
    start();
    pear_register(c, "timed", NULL, "rr");
    pear_register_async(c, "timed", 0, NULL, NULL);
    pear_register(c, "add", add, "rr");
    pear_register(c, "lazy", NULL, "rr");
    pear_set_resolver(c, resolve_test_task, &resolutions);
    pear_register(c, "nested", NULL, "rrr");
    pear_register_async(c, "nested", sizeof(TestCall), nested_call, NULL);
    pear_register(c, "down", NULL, "r");
    pear_register_async(c, "down", sizeof(TestCall), count_down, NULL);
    pear_register(c, "failure", failure_linear, "t");
    pear_register(c, "read", read_task, "r");
    pear_register_async(c, "read", 0, read_replay, NULL);
    PearValue *lock = (PearValue *)ok(B("std.concurrency.lock"));
    PearTaskGroup *group = pear_scope_enter(c);
    PearValue *args[] = {lock, N(2), N(7)};
    PearValue *first = O(pear_async(c, group, "nested", 3, args));
    PearValue *second = O(pear_async(c, group, "timed", 2, args));
    CHECK(integer(O(pear_await_take(c, first))) == 51);
    CHECK(integer(O(pear_await(c, second))) == 42);
    CHECK(integer(O(pear_await(c, second))) == 42);
    PearValue *depth = N(4096);
    CHECK(integer(O(pear_await_take(c, O(pear_async(c, group, "down", 1, &depth))))) == 17);
    ok(O(pear_scope_leave(c, group)));
    CHECK(atomic_load(&frame_releases) == 2);

    /* On one worker the callback can finish only if a parked timer yields.
     * Neither arrival nor observation of an async Err cancels the sleeper. */
    atomic_store(&timer_parked, 0);
    group = pear_scope_enter(c);
    PearValue *slow[] = {lock, N(60000)};
    PearValue *pending = O(pear_async(c, group, "timed", 2, slow));
    while (!atomic_load(&timer_parked)) sched_yield();
    PearValue *payload = S("handled");
    PearValue *owned = pear_clone(c, payload);
    PearValue *failed = O(pear_async(c, group, "failure", 1, &owned));
    PearValue *handled = O(pear_await_take(c, failed));
    CHECK(pear_result_value(c, handled) == owned && !pear_cancelled(c));
    PearValue *capture = I(40), *arg = I(2);
    PearValue *callback = O(pear_function_borrowed(c, "add", 1, &capture));
    PearValue *job = O(pear_async_invoke(c, group, callback, 1, &arg));
    pear_assign_owned(c, arg, pear_int(99));
    CHECK(integer(O(pear_await(c, job))) == 42);
    pear_scope_fail(c, group, pear_result(0, pear_int(91)));
    CHECK(!pear_await(c, pending) && c->cancellation_fault);
    CHECK(integer(pear_result_value(c, O(pear_scope_leave(c, group)))) == 91);
    CHECK(atomic_load(&frame_releases) == 3);
    ok(B("std.concurrency.acquire", lock)); ok(B("std.concurrency.release", lock));

    group = pear_scope_enter(c);
    for (int i = 0; i < 128; ++i) {
        owned = pear_int(i);
        PearValue *discarded = pear_async(c, group, "failure", 1, &owned);
        CHECK(task_join(c, discarded->as.task));
        pear_drop(c, discarded);
    }
    CHECK(!pear_cancelled(c));
    CHECK(integer(pear_result_value(c, O(pear_scope_leave(c, group)))) == 0);
    async_error_order(lock);
    async_registration_failures();
    nested_cleanup();
    cleanup_lock_owner(lock);
    CHECK(!recursive_cleanup(4096));
    CHECK(!strcmp(pear_context_error(c), "nested task cleanup exceeds helper stack budget"));
    clear_error();
    ok(O(recursive_cleanup(8)));
    CHECK(atomic_load(&chain_left) == 9);
    pear_register(c, "child_error", child_error, "r");
    pear_register(c, "body_error", NULL, "r");
    pear_register_async(c, "body_error", sizeof(TestCall), body_error, NULL);
    group = pear_scope_enter(c);
    unsigned before = destructors;
    PearValue *body = O(pear_async(c, group, "body_error", 1, &payload));
    PearValue *original = O(pear_await_take(c, body));
    CHECK(integer(pear_result_value(c, original)) == 73 && destructors == before + 1);
    ok(O(pear_scope_leave(c, group)));
    pear_register(c, "update", NULL, "rr");
    pear_register_async(c, "update", sizeof(TestCall), update_record, NULL);
    group = pear_scope_enter(c);
    PearValue *values[] = {N(0), I(2)};
    PearValue *update = O(pear_async(c, group, "update", 2, values));
    CHECK(integer(pear_result_value(c, O(pear_await(c, update)))) == 9);
    ok(O(pear_scope_leave(c, group)));
    const char *recording = ".groundwork/cache/runtime/async.json";
    write_fixture(recording, "{\"version\":1,\"calls\":[{\"effect\":\"std.files.Files\","
                  "\"operation\":\"read\",\"arguments\":[\"key\"],\"result\":{\"Ok\":\"saved\"}}]}");
    PearProviderScope *provider = pear_provide(c, "std.files.Files", B("Replay", S(recording)));
    group = pear_scope_enter(c);
    PearValue *key = S("key");
    text(ok(O(pear_await_take(c, O(pear_async(c, group, "read", 1, &key))))), "saved");
    ok(O(pear_scope_leave(c, group)));
    CHECK(!B("std.files.read", key)); clear_error();
    pear_end_provide(c, provider);
    CHECK(!remove(recording));
    finish();
}
#endif
int main(int argc, char **argv) {
#if defined(PEAR_DESKTOP) && defined(__linux__)
    if (argc == 2 && !strcmp(argv[1], "--desktop")) {
        desktop_controls();
        puts("runtime desktop: events, updates, invalid controls, close and task cleanup passed");
        return 0;
    }
#endif
    if (argc == 2 && !strcmp(argv[1], "--regex")) {
        regex_values(); capture_matches();
        puts("runtime regex: syntax, captures, limits, Unicode, pathological cases and scan boundaries passed"); return 0;
    }
    if (argc == 2 && !strcmp(argv[1], "--arguments")) {
        program_arguments(); puts("runtime arguments: context ownership, UTF-8 and allocation cleanup passed"); return 0;
    }
    if (argc == 2 && !strcmp(argv[1], "--prelude")) {
        primitive_values(); puts("runtime prelude: conversions, UTF-8 strings, domain errors and allocation cleanup passed"); return 0;
    }
    if (argc == 2 && !strcmp(argv[1], "--batch")) {
        batches(); puts("runtime batch: reuse, isolation and cleanup passed"); return 0;
    }
    if (argc == 2 && !strcmp(argv[1], "--temporal-values")) {
        temporal_values(); puts("runtime temporal: UTC components, strict calendar bounds, round trips and allocation cleanup passed"); return 0;
    }
    CHECK(!setenv("NO_PROXY", "*", 1));
    CHECK(!setenv("no_proxy", "*", 1));
    signal(SIGPIPE, SIG_IGN);
    if (argc == 2 && !strcmp(argv[1], "--tasks")) {
        concurrency(); move_identity(); shared_read_loan(); task_fault_boundaries();
        puts("runtime tasks: scopes, locks, ownership, cancellation and failure passed"); return 0;
    }
#if defined(PEAR_ASYNC) && !defined(__wasm__)
    CHECK(!setenv("PEAR_WORKERS", "1", 0));
    if (argc == 2 && !strcmp(argv[1], "--async-tasks")) {
        async_tasks(); puts("runtime: async task lifecycle passed"); return 0;
    }
    if (argc == 2 && !strcmp(argv[1], "--async-waits")) {
        async_waits(); puts("runtime: async I/O waits passed"); return 0;
    }
    if (argc == 1 || (argc == 3 && !strcmp(argv[1], "--adapter"))) {
        async_tasks(); async_waits();
    }
#endif
    if (argc == 2 && !strcmp(argv[1], "--network")) {
        network(); network_server(); puts("runtime network: loopback and socket cleanup passed"); return 0;
    }
    if (argc == 3 && !strcmp(argv[1], "--adapter")) native_adapter(argv[2]);
    cli_streams(); terminal_io(); program_arguments(); process_values(); scalars(); arithmetic(); containers(); globals_and_calls(); calls(); unboxed_scalars(); positional_access(); direct_calls(); strings_data_math(); primitive_values(); temporal_values();
    regex_values(); capture_matches(); filesystem_replay(); temporal_crypto(); network(); network_server(); concurrency(); batches(); allocation_cleanup();
    move_identity(); output_and_failures(); capture_replay(); allocation_edges(); shared_read_loan(); typed_boundaries(); task_fault_boundaries();
    secrets_and_environment(); builders_and_codepoints(); buffered_stdout_writers(); json_values(); json_documents(); file_streams();
    map_index(); shared_text(); shared_across_threads(); sorting(); container_growth();
#ifdef PEAR_UI_RUNTIME_TEST
    runtime_ui_ownership();
    ++cases;
    ui_binding_tests();
#endif
    printf("runtime: %u behavioral groups passed\n", cases);
    return 0;
}
