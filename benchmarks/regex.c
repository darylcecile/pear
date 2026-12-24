/* Run from the checkout as described in docs/regex.md. Use the production
   matcher with only its prefix scanner switched between the two paths. */
#include "../runtime/pear_runtime.c"

enum { SAMPLES = 7, BYTES = 1024 * 1024 };

static void check(int ok, const char *message) {
    if (!ok) { fprintf(stderr, "regex benchmark: %s\n", message); exit(1); }
}
static double now(void) {
    struct timespec t;
    check(clock_gettime(CLOCK_MONOTONIC, &t) == 0, "clock failed");
    return (double)t.tv_sec + (double)t.tv_nsec * 1e-9;
}
static int compare_samples(const void *a, const void *b) {
    double x = *(const double *)a, y = *(const double *)b;
    return (x > y) - (x < y);
}
static void measure_captures(PearContext *context, const char *input, size_t size) {
    const char *pattern = "item-(\\p{L}{2,4})([0-9]+)(?=!)";
    PearValue *source = pear_string(pattern, strlen(pattern));
    PearValue *result = pear_builtin(context, "std.regex.compile", 1, &source);
    check(pear_result_is_ok(context, result), "capture pattern failed to compile");
    PearValue *rule = pear_result_take(context, result);
    PearValue *text = pear_string(input, size);
    PearValue *args[] = {rule, text};
    PearValue *index = pear_nat(2);
    double times[SAMPLES];
    for (int sample = -1; sample < SAMPLES; ++sample) {
        double begin = now();
        for (int i = 0; i < 32; ++i) {
            PearValue *answer = pear_builtin(context, "std.regex.captures", 2, args);
            check(pear_result_is_ok(context, answer), "capture failed");
            const PearValue *groups = pear_result_value(context, answer);
            check(pear_length(context, groups) == 3, "missing capture");
            const PearValue *digits = pear_index(context, groups, index);
            check(pear_as_nat(context, pear_field(context, digits, "begin")) == size - 5 &&
                  pear_as_nat(context, pear_field(context, digits, "end")) == size - 3 &&
                  !strcmp(pear_as_string(context, pear_field(context, digits, "text"), NULL), "42"),
                  "wrong capture");
            pear_drop(context, answer);
        }
        double elapsed = now() - begin;
        check(elapsed > 0 && !pear_context_failed(context), "timed captures");
        if (sample >= 0) times[sample] = elapsed / 32;
    }
    qsort(times, SAMPLES, sizeof(double), compare_samples);
    printf("capture API         %7zu bytes x 32  %s %9.2f us (includes result handling)\n",
           size, RX_SCANNER, times[SAMPLES / 2] * 1e6);
    pear_drop(context, index); pear_drop(context, text); pear_drop(context, rule);
    pear_drop(context, result); pear_drop(context, source);
}
static void measure(PearContext *context, const char *name, const char *pattern,
                    const char *input, size_t size, int expected, int repetitions) {
    PearValue *source = pear_string(pattern, strlen(pattern));
    PearValue *result = pear_builtin(context, "std.regex.compile", 1, &source);
    check(pear_result_is_ok(context, result), "pattern failed to compile");
    PearValue *rule = pear_result_take(context, result);
    PearValue *text = pear_string(input, size);
    PearValue *args[] = {rule, text};
    PearValue *answer = pear_builtin(context, "std.regex.is_match", 2, args);
    check(pear_as_bool(context, answer) == expected && !pear_context_failed(context), name);
    const Regex *compiled = rule->as.resource->regex;
    const unsigned char *bytes = (const unsigned char *)text->as.text.bytes;
    int compare = RX_SIMD && compiled->prefix_size;
    double times[2][SAMPLES];
    for (int sample = -1; sample < SAMPLES; ++sample) {
        for (int pass = 0; pass <= compare; ++pass) {
            int simd = compare && ((sample + pass + 1) % 2);
            double begin = now();
            for (int i = 0; i < repetitions; ++i)
                check(rx_search(context, compiled, bytes, size, simd) == expected, name);
            double elapsed = now() - begin;
            check(elapsed > 0 && !pear_context_failed(context), name);
            if (sample >= 0) times[simd][sample] = elapsed / repetitions;
        }
    }
    for (int path = 0; path <= compare; ++path)
        qsort(times[path], SAMPLES, sizeof(double), compare_samples);
    double scalar = times[0][SAMPLES / 2];
    printf("%-19s %7zu bytes x %2d  %-6s %9.2f us", name, size, repetitions,
           compiled->prefix_size ? "scalar" : "NFA", scalar * 1e6);
    if (compare) {
        double vector = times[1][SAMPLES / 2];
        printf("  %s %9.2f us  %5.2fx", RX_SCANNER, vector * 1e6, scalar / vector);
    }
    putchar('\n');
    pear_drop(context, answer); pear_drop(context, text); pear_drop(context, rule);
    pear_drop(context, result); pear_drop(context, source);
}
int main(void) {
    printf("regex matcher: %s, %d samples (median), %s\n", __VERSION__, SAMPLES,
           RX_SIMD ? "scalar vs " RX_SCANNER : "scalar only");
    PearContext *context = pear_context_new();
    char *input = malloc(BYTES);
    check(context && input, "allocation failed");
    const char *pattern = "item-[0-9]+$";
    memset(input, 'a', BYTES);
    measure(context, "prefix miss", pattern, input, BYTES, 0, 32);
    /* Put the hit in lane 15 of the last full vector, not the scalar tail. */
    const char late[] = "item-123456789012";
    size_t at = BYTES - (sizeof(late) - 1);
    memcpy(input + at, late, sizeof(late) - 1);
    measure(context, "prefix late hit", pattern, input, BYTES, 1, 32);
    for (size_t i = 0; i < at; i += 16) memcpy(input + i, "iXXX-", 5);
    measure(context, "false candidates", pattern, input, BYTES, 1, 32);
    const char code[] = "item-Δé42!";
    memset(input, 'a', BYTES);
    memcpy(input + BYTES - (sizeof(code) - 1), code, sizeof(code) - 1);
    measure_captures(context, input, BYTES);
    memset(input, 'a', 32768); input[32767] = '!';
    measure(context, "NFA near miss", "^(a|aa)+$", input, 32768, 0, 8);
    measure(context, "flags and lookahead", "(?i)^a{2,}(?=!)", input, 32768, 1, 8);
    free(input); pear_context_free(context);
    return 0;
}
