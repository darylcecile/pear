/* The boundary between Pear programs and the native UI host (crates/pear-ui-host).
 * All functions run on the thread that opened the window. No function calls Pear.
 * Open native windows on the main thread. For headless worker threads, a stack
 * of at least 2 MiB is recommended for trees up to the full depth of 128.
 * Input buffers must be readable and aligned for the call; output buffers writable and aligned.
 * The host copies every input before it returns. Strings are UTF-8 with a length.
 * Colors: 0 = unset, (1 << 40) | token = theme color, (2 << 40) | 0xRRGGBBAA = fixed color. */
#ifndef PEAR_UI_H
#define PEAR_UI_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define PEAR_UI_ABI 1u

typedef struct PearUi PearUi;
typedef struct { const char *data; size_t length; } PearUiText;

enum { PEAR_UI_HEADLESS = 1 };
enum { PEAR_UI_DONE = 0, PEAR_UI_UPDATE = 1, PEAR_UI_BUILD = 2, PEAR_UI_FAILED = -1 };

typedef enum {
    PEAR_UI_COLUMN, PEAR_UI_ROW, PEAR_UI_STACK, PEAR_UI_SCROLL, PEAR_UI_LAZY,
    PEAR_UI_TEXT, PEAR_UI_INPUT, PEAR_UI_CANVAS
} PearUiKind;

typedef enum {
    PEAR_UI_ROLE_NONE, PEAR_UI_ROLE_GROUP, PEAR_UI_ROLE_TEXT, PEAR_UI_ROLE_HEADING,
    PEAR_UI_ROLE_BUTTON, PEAR_UI_ROLE_CHECKBOX, PEAR_UI_ROLE_SWITCH, PEAR_UI_ROLE_TEXT_INPUT,
    PEAR_UI_ROLE_SLIDER, PEAR_UI_ROLE_LIST, PEAR_UI_ROLE_LIST_ITEM, PEAR_UI_ROLE_IMAGE,
    PEAR_UI_ROLE_LINK, PEAR_UI_ROLE_PROGRESS, PEAR_UI_ROLE_STATUS, PEAR_UI_ROLE_ALERT
} PearUiRole;

/* Node flags. */
enum {
    PEAR_UI_FOCUS = 1,       /* keyboard focus and Tab order */
    PEAR_UI_CLICK = 2,       /* click, Enter and Space */
    PEAR_UI_CHECKED = 4,
    PEAR_UI_DISABLED = 8,
    PEAR_UI_DRAG = 16,       /* pointer events; arrow keys when value fields are set */
    PEAR_UI_MULTILINE = 32,
    PEAR_UI_PASSWORD = 64,
    PEAR_UI_DECORATIVE = 128 /* hidden from assistive technology */
};

/* PearUiStyle.set bits. An unset field uses the widget default. */
enum {
    PEAR_UI_SET_PADDING_X = 1 << 0, PEAR_UI_SET_PADDING_Y = 1 << 1, PEAR_UI_SET_GAP = 1 << 2,
    PEAR_UI_SET_WIDTH = 1 << 3, PEAR_UI_SET_HEIGHT = 1 << 4, PEAR_UI_SET_MIN_WIDTH = 1 << 5,
    PEAR_UI_SET_MAX_WIDTH = 1 << 6, PEAR_UI_SET_MIN_HEIGHT = 1 << 7, PEAR_UI_SET_MAX_HEIGHT = 1 << 8,
    PEAR_UI_SET_GROW = 1 << 9, PEAR_UI_SET_ALIGN = 1 << 10, PEAR_UI_SET_JUSTIFY = 1 << 11,
    PEAR_UI_SET_RADIUS = 1 << 12, PEAR_UI_SET_BORDER = 1 << 13, PEAR_UI_SET_SHADOW = 1 << 14,
    PEAR_UI_SET_OPACITY = 1 << 15, PEAR_UI_SET_TEXT_SIZE = 1 << 16, PEAR_UI_SET_WEIGHT = 1 << 17,
    PEAR_UI_SET_ANIMATE = 1 << 18
};
enum { PEAR_UI_ALIGN_START, PEAR_UI_ALIGN_CENTER, PEAR_UI_ALIGN_END, PEAR_UI_ALIGN_STRETCH, PEAR_UI_ALIGN_BETWEEN };

/* Paint only: a state change never needs a new layout. */
typedef struct {
    uint64_t background, color, border_color;
    float opacity; /* negative = unset */
} PearUiLook;

typedef struct {
    uint32_t set;
    float padding_x, padding_y, gap, width, height, min_width, max_width, min_height, max_height;
    float grow, radius, border, shadow, opacity, text_size;
    uint32_t align, justify, weight, animate_ms;
    uint64_t background, color, border_color;
    PearUiLook hover, press, focus;
} PearUiStyle;

typedef struct {
    PearUiKind kind;
    PearUiRole role;
    uint32_t flags;
    uint32_t level;           /* heading level */
    PearUiText text;          /* visible text, or the value of an input */
    PearUiText label;         /* accessible name; empty = use text */
    PearUiText description;
    PearUiText hint;          /* input placeholder */
    const PearUiStyle *style; /* NULL = defaults */
    uint64_t content;         /* slot, or 0 */
    double value, minimum, maximum, step; /* slider, progress; LAZY: count, first, end, row height */
} PearUiNode;

typedef enum {
    PEAR_UI_NO_EVENT, PEAR_UI_CLICKED, PEAR_UI_CHANGED_TEXT, PEAR_UI_CHANGED_VALUE, PEAR_UI_SUBMITTED,
    PEAR_UI_POINTER
} PearUiEventKind;

typedef struct {
    PearUiEventKind kind;
    PearUiText text;  /* valid until the next pear_ui_pass */
    double value;
    float x, y;       /* pointer position inside the node */
    uint32_t pressed;
} PearUiEvent;

typedef enum { PEAR_UI_PAINT_RECT, PEAR_UI_PAINT_CIRCLE, PEAR_UI_PAINT_LINE, PEAR_UI_PAINT_TEXT,
    PEAR_UI_BEGIN_PATH, PEAR_UI_MOVE_TO, PEAR_UI_LINE_TO, PEAR_UI_QUAD_TO, PEAR_UI_CUBIC_TO,
    PEAR_UI_CLOSE_PATH, PEAR_UI_DRAW_PATH, PEAR_UI_STATE, PEAR_UI_ROTATE, PEAR_UI_TRANSFORM,
    PEAR_UI_CLIP, PEAR_UI_LINEAR, PEAR_UI_RADIAL, PEAR_UI_IMAGE, PEAR_UI_BLEND, PEAR_UI_GRADIENT_END,
    PEAR_UI_GPU_VERTEX = 20, PEAR_UI_GPU_UNIFORM, PEAR_UI_GPU_TEXTURE,
    PEAR_UI_GPU_SHADER, PEAR_UI_GPU_NATIVE } PearUiPaintKind;
/* RECT: x y w h radius. CIRCLE: center x y, radius. LINE: from x y to w h. stroke 0 = fill.
 * CURVES: control points then endpoint, in x y w h radius stroke. TRANSFORM: a b c d tx ty.
 * STATE: x=0 save, x=1 restore. ROTATE: x degrees. BLEND: x mode. CLIP uses the current path.
 * LINEAR: x y to w h. RADIAL: x y, w radius. GRADIENT_END supplies the second color and fills.
 * IMAGE: destination x y w h; radius stroke are source width and height; text holds RGBA bytes.
 * GPU_VERTEX: normalized x y and UV in w h. GPU_UNIFORM: four floats in x y w h.
 * GPU_TEXTURE: x y dimensions and RGBA hex in text. GPU_SHADER/NATIVE: x animation flag,
 * text is WGSL source or registered renderer name. Each draw consumes its inputs. */
typedef struct {
    PearUiPaintKind kind;
    float x, y, w, h, radius, stroke, size;
    uint64_t color;
    PearUiText text;
} PearUiPaint;

/* One entry of the accessibility tree, in reading order. Valid until the next host call. */
typedef struct {
    uint64_t id;
    uint32_t depth, role, flags, level, focused;
    PearUiText name, description, value;
    float x, y, w, h;
} PearUiAccessible;

typedef struct { uint64_t id; PearUiText code, message, name; } PearUiIssue;

typedef enum {
    PEAR_UI_SEND_CLICK, PEAR_UI_SEND_TEXT, PEAR_UI_SEND_KEY, PEAR_UI_SEND_VALUE, PEAR_UI_SEND_RESIZE
} PearUiSendKind;

uint32_t pear_ui_abi(void);
/* NULL on failure. Then pear_ui_error(NULL) stays valid until the next call. */
PearUi *pear_ui_open(PearUiText title, float width, float height, uint32_t flags);
void pear_ui_close(PearUi *ui);
PearUiText pear_ui_error(const PearUi *ui); /* valid until the next host call */

/* Block until a frame is needed. 1 = draw, 0 = closed, -1 = failed. The first call returns 1.
 * A headless window never blocks and returns 1 until it is closed. */
int pear_ui_next(PearUi *ui);
/* Finish the previous pass and start the next one: UPDATE then BUILD for each queued event,
 * or just BUILD when there is no event. DONE ends the frame. */
int pear_ui_pass(PearUi *ui);

/* Identity. A scope is the exact, interned triple (parent scope, site, key), never only a hash: a
 * collision could give stored state to a view of another type. Ids are not used again while the
 * window is open. A repeated scope in one pass is an error. */
int pear_ui_push(PearUi *ui, uint64_t site, uint64_t key);
int pear_ui_pop(PearUi *ui);
uint64_t pear_ui_scope(const PearUi *ui);
/* True if the scope was visited or reused in the last completed build pass. */
int pear_ui_alive(const PearUi *ui, uint64_t scope);
/* Append the retained nodes of the current scope. 1 = reused, 0 = the component must run. */
int pear_ui_reuse(PearUi *ui);

/* Nodes go to the innermost open slot. The caller records a slot, then places it at most once. */
uint64_t pear_ui_slot(PearUi *ui, uint64_t site); /* also enters the slot's scope; 0 = failed */
int pear_ui_end_slot(PearUi *ui);
/* Close a row slot: 1 = single child placed, 0 = closed slot needs a group, -1 = error. */
int pear_ui_end_row(PearUi *ui);
int pear_ui_place(PearUi *ui, uint64_t slot);
uint64_t pear_ui_node(PearUi *ui, uint64_t site, const PearUiNode *node); /* 0 = failed */
int pear_ui_paint(PearUi *ui, uint64_t node, const PearUiPaint *items, size_t count);
/* Visible rows, with overscan, of the LAZY node that this scope will add at this site. */
int pear_ui_window(PearUi *ui, uint64_t site, uint64_t count, double row_height, uint64_t *first, uint64_t *end);

/* 1 if the event of this update pass belongs to the node. Always 0 in a build pass. */
int pear_ui_event(PearUi *ui, uint64_t node, PearUiEvent *event);

/* Accessibility and tests. They use the last committed frame. */
int pear_ui_accessible(PearUi *ui, const PearUiAccessible **items, size_t *count);
int pear_ui_audit(PearUi *ui, const PearUiIssue **issues, size_t *count);
int pear_ui_send(PearUi *ui, PearUiSendKind kind, uint64_t node, PearUiText text, double x, double y);
int pear_ui_screenshot(PearUi *ui, PearUiText path);

#ifdef __cplusplus
}
#endif
#endif
