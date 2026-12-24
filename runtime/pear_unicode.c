/* Private Unicode General_Category tables. The same version runs on every host. */
#include "pear_categories.inc"

static unsigned rx_property(const unsigned char *name, size_t len) {
    static const char *const groups[] = {
        "Letter", "Mark", "Number", "Punctuation", "Symbol", "Separator", "Other"
    };
    static const char initials[] = "LMNPSZC";
    size_t count = sizeof(rx_categories) / sizeof(*rx_categories);
    if (len == 2) {
        for (size_t i = 0; i < count; ++i)
            if (!memcmp(name, rx_categories[i], 2)) return (unsigned)i + 1;
    }
    for (size_t i = 0; i < sizeof(groups) / sizeof(*groups); ++i)
        if ((len == 1 && name[0] == (unsigned char)initials[i]) ||
            (len == strlen(groups[i]) && !memcmp(name, groups[i], len)))
            return (unsigned)initials[i];
    return 0;
}

static int rx_property_matches(unsigned property, uint32_t ch) {
    unsigned category;
    if (ch < 128) category = rx_ascii_categories[ch];
    else {
        /* Each entry packs the first scalar in the run and its five-bit category. */
        size_t low = 0, high = sizeof(rx_category_ranges) / sizeof(*rx_category_ranges);
        while (low + 1 < high) {
            size_t mid = low + (high - low) / 2;
            if ((rx_category_ranges[mid] >> 5) <= ch) low = mid;
            else high = mid;
        }
        category = rx_category_ranges[low] & 31u;
    }
    return property == category + 1 || property == (unsigned char)rx_categories[category][0];
}
