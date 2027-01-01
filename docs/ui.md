# Build a user interface

Use `std.ui` to make a window from small components called views.
A view tells what the window shows for the current data.
When the data changes, Pear builds the view again and updates the window.

[First window](#your-first-window) · [State and actions](#state-and-actions) ·
[Lists and keys](#lists-and-keys) · [Layout and styles](#layout-and-styles) ·
[Widgets](#built-in-widgets) · [Components](#custom-components) ·
[Animation](#animation) · [Performance](#performance) ·
[Accessibility](#accessibility) · [Manual loop](#run-your-own-loop) ·
[Platforms](#platforms-and-limits) · [Errors](#error-codes)

## Your first window

Save this program as `main.pr`. Run `pear run main.pr`.

```pear
import std.ui as ui

view Counter() {
  var count = 0
  Column(gap: 12, style: ui.Style(padding: 24)) {
    Heading("Counter")
    Text("Count: " + count.to_string())
    Button("Add", on_click: fn() { count += 1 })
  }
}

try ui.run("Counter", view { Counter() })
```

Select **Add**. The text changes to `Count: 1`.

- `view` declares a component. A view has no return type.
- Each widget call adds a widget. The order of the calls is the order in the window.
- Widget names such as `Column` and `Button` need no import in a view.
- `try ui.run(title, view { Counter() })` opens the window.
  It returns when the user closes the window.
  The block must contain exactly one view or widget call.

## State and actions

A `var` at the top level of a view is **saved state**.
It keeps its value while the view stays in the window.
Pear releases it when the view goes away.
Two uses of the same view have separate state.
A `var` in a nested block, such as an `if` block, is temporary.

An **action** is a `fn() { }` that you give to `on_click`, `on_submit`
or an `Action` parameter. Only an action can change data.
The view itself only reads data. This is how Pear handles a click:

1. The user selects a button.
2. Pear runs the view to find the button's action, and runs the action once.
3. Pear runs the view again with the new data.
4. Pear compares the new widgets with the last ones. It draws only the changes.

A view can run many times for one event. An action runs once.

To share data between views, keep the data in the parent.
Lend it with `mut` to the view that changes it:

```pear
view Field(mut name: String) {
  Column(gap: 4) {
    Text("Name")
    Input(mut name, label: "Name", hint: "Your name")
  }
}

view Greeting() {
  var name = ""
  Column(gap: 8) {
    Field(mut name)
    Text(if name == "" { "Hello!" } else { "Hello, " + name + "!" })
  }
}
```

An action that uses an effect, such as a file, needs `uses` on the view.
You cannot use `try` in a view or an action.
Use `match` in the action and show the result:

```pear
import std.files as files
import std.files.{ Files }

view Notes() uses Files {
  var note = ""
  var message = ""
  Column(gap: 8) {
    Column(gap: 4) {
      Text("Note")
      Input(mut note, label: "Note", multiline: true)
    }
    Button("Save", on_click: fn() {
      match files.write("note.txt", note) {
        Ok(_) => { message = "Saved." }
        Err(error) => { message = "Could not save the note." }
      }
    })
    Status(message)
  }
}
```

## Lists and keys

Use `for` in a view to make one row for each item:

```pear
import std.data as data
import std.ui.{ Style }

class Todo {
  var done: Bool = false
  construct(id: Nat, name: String) {}
}

view Todos(mut todos: List[Todo]) {
  Column(gap: 4) {
    for todo at i in mut todos by todo.id {
      Row(gap: 8) {
        Checkbox(mut todo.done, label: todo.name, style: Style(grow: 1))
        Button("Remove", name: "Remove " + todo.name, on_click: fn() {
          data.remove(mut todos, i)
        })
      }
    }
  }
}
```

- `mut todos` lets each row change its item, here `todo.done`.
- `at i` gives the index. It starts at 0.
- `by todo.id` gives each row a **key**. Saved state and keyboard focus
  follow the key when rows move. Each key must be different.

`at`, `mut` and `by` are optional. They work only in a view.
Use a key if the user can add, remove or sort rows. Do not use the index as a key.

The button shows `Remove`, but a screen reader says `Remove Buy pears`.
Without `name`, every row has a button with the same name,
and [`ui.audit`](#check-with-uiaudit) reports `duplicate-name`.

![The todo example: a "New todo" label, a text field, an Add button and three todos with quiet Remove buttons](images/ui-todos.png)

See [the complete todo app](../examples/ui/todos.pr).

After an action changes the list, do not use the row name again in that action.
The name can then refer to a different item. Use the row first, then change the list.
To remove the row as the last step is correct:

```pear
import std.data as data

view Basket(mut fruits: List[String]) {
  var message = ""
  Column(gap: 8) {
    for fruit at i in mut fruits by fruit {
      Button("Remove " + fruit, on_click: fn() {
        message = "Removed " + fruit + "."
        data.remove(mut fruits, i)
      })
    }
    Status(message)
  }
}
```

In the code that builds a view, `return`, `break` and `continue` cannot leave
a layout or a child block that is still open. In an action, `return` is fine.
Use `if` to leave out a widget:

```pear
view Guests(names: List[String]) {
  Column(gap: 4) {
    for name in names {
      if name != "" { Text(name) }
    }
  }
}
```

## Layout and styles

| Widget | Use it to |
| --- | --- |
| `Column`, `Row` | Put children from top to bottom, or from left to right. `gap` sets the space between them. |
| `Stack` | Put children on top of each other. The last child is on top. |
| `Scroll` | Let the user scroll its children. |
| `Spacer` | Fill the free space between neighbors. |
| `Divider` | Draw a line between groups. Screen readers ignore it. |

Each widget takes a `style: Style`. A field that you do not set keeps the
widget default. These fields are the most useful:

- Size: `width`, `height`, `min_width`, `max_width`, `min_height`, `max_height`, `grow`.
- Space: `padding`, `padding_x`, `padding_y`, `gap`.
- Placement: `align` places children across the layout; `justify` places them
  along it. Both take `ui.begin`, `ui.center` or `ui.end`. `ui.stretch` works
  only for `align`. `ui.between` works only for `justify`.
- Paint: `background`, `color`, `border`, `border_color`, `radius`, `shadow`, `opacity`.
- Text: `text_size`, `weight`.
- States: `hover`, `press` and `focus` each take a `Look`. A look changes only
  colors and opacity.

This row keeps the button at the right edge. The input takes the free space:

```pear
import std.ui as ui
import std.ui.{ Look, Style, theme }

let line = Style(align: ui.center)
let fill = Style(grow: 1)
let quiet = Style(background: theme.background, color: theme.muted, border: 0,
  hover: Look(background: theme.surface, color: theme.danger))

view Search(mut text: String, on_clear: Action) {
  Row(gap: 8, style: line) {
    Text("Search")
    Input(mut text, label: "Search", style: fill)
    Button("Clear", style: quiet, disabled: text == "", on_click: on_clear)
  }
}
```

Use `with` to make a variant of a style:

```pear
import std.ui.{ Look, Style, theme }

let primary = Style(padding_x: 16, radius: 8,
  background: theme.accent, color: theme.on_accent, hover: Look(opacity: 0.9))
let delete = primary with { background: theme.danger, color: theme.on_danger }

view Choices(on_save: Action, on_delete: Action) {
  Row(gap: 8) {
    Button("Save", style: primary, on_click: on_save)
    Button("Delete", style: delete, on_click: on_delete)
  }
}
```

Use `theme` colors. They follow the system light, dark and high contrast
settings. The names are `background`, `surface`, `raised`, `text`, `muted`,
`accent`, `on_accent`, `danger`, `on_danger`, `border`, `focus` and `track`.
`ui.rgb(63, 112, 24)` gives a fixed color. It does not change with the settings.
If you set only `background`, Pear picks a text color with enough contrast.
For a translucent `background`, Pear uses the color that shows through it.

## Built-in widgets

| Widget | Use it to | Main arguments |
| --- | --- | --- |
| `Text` | Show plain text. | `value` |
| `Heading` | Show a title. | `value`, `level` 1 to 6 |
| `Status` | Show a message that changes. Screen readers announce it. | `value` |
| `Progress` | Show progress from 0 to 1. | `value`, `label` |
| `Button` | Run an action. | `label`, `on_click`, `disabled`, `name` |
| `Input` | Edit text. | `mut value`, `label`, `hint`, `password`, `multiline`, `on_submit` |
| `Checkbox`, `Switch` | Turn a choice on or off. | `mut value`, `label` |
| `Slider` | Pick a number in a range. | `mut value`, `label`, `minimum`, `maximum`, `step` |
| `Canvas` | Draw shapes and text. | `width`, `height`, `label`, `draw`, `decorative` |
| `LazyColumn` | Show a long list. See [Performance](#performance). | `row_height`, `label` |

[ui.pr](../stdlib/std/ui.pr) lists every argument and default.
Ignore the first two parameters there, `ui` and `site`. Pear supplies them.
If you declare a view with the same name as a widget, Pear uses your view.

`Input`, `Slider` and `Progress` do not draw their `label`.
The label is the name that a screen reader says.
To show the name on the screen too, put a `Text` with the same words above
or next to the control. A `hint` is not a label. It goes away when the user types.
`Button`, `Checkbox` and `Switch` draw their label.

```pear
view Settings() {
  var name = ""
  var password = ""
  var alerts = true
  var volume = 0.5
  var message = ""
  Column(gap: 16) {
    Column(gap: 4) {
      Text("Name")
      Input(mut name, label: "Name", hint: "Your name")
    }
    Column(gap: 4) {
      Text("Password")
      Input(mut password, label: "Password", password: true, on_submit: fn() {
        message = "Signed in."
      })
    }
    Switch(mut alerts, label: "Alerts")
    Column(gap: 4) {
      Text("Volume")
      Slider(mut volume, label: "Volume", minimum: 0, maximum: 1, step: 0.1)
    }
    Status(message)
  }
}

view Download(file: String, done: Float) {
  Column(gap: 4) {
    Text("Downloading " + file)
    Progress(done, label: "Downloading " + file)
  }
}
```

**Enter** in an input runs `on_submit`. In a `multiline` input, **Enter**
adds a new line, and **Cmd+Enter** on macOS or **Ctrl+Enter** on Linux runs `on_submit`.
Text is plain. A `Text` cannot mix fonts, colors or links in one string.

## Custom components

Start at level 1. Go to the next level only when you need it.

### Level 1: combine widgets

Put widgets in a view. Add a `content: View` parameter to take a child block.
Call `content()` where the children go.

```pear
import std.ui.{ Style, theme }

let card = Style(padding: 16, radius: 12, border: 1,
  background: theme.surface, border_color: theme.border)

view Card(title: String, content: View) {
  Column(gap: 12, style: card) {
    Heading(title, level: 2)
    content()
  }
}

view Profile(signed_in: Bool) {
  Card("Account") {
    if signed_in { Text("Welcome back.") } else { Text("Sign in first.") }
  }
}
```

To pass a second block, use a named argument: `footer: view { Text("End") }`.

### Level 2: own state and events

A component can keep its own `var`, change the caller's data through `mut`,
and report an event through an `Action` parameter.

```pear
import std.ui as ui
import std.ui.{ Style }

view Stepper(mut value: Nat, label: String, limit: Nat, on_limit: Action) {
  Row(gap: 12, style: Style(align: ui.center)) {
    Button("−", name: "Fewer " + label, disabled: value == 0, on_click: fn() {
      value -= 1
    })
    Text(value.to_string() + " " + label)
    Button("+", name: "More " + label, disabled: value >= limit, on_click: fn() {
      value += 1
      if value == limit { on_limit() }
    })
  }
}

view Basket() {
  var pears = 2
  var message = ""
  Column(gap: 8) {
    Stepper(mut pears, "pears", limit: 6, on_limit: fn() {
      message = "The basket is full."
    })
    Status(message)
  }
}
```

The buttons show `−` and `+`. Screen readers say `Fewer pears` and `More pears`.
Call an `Action` parameter only in an action, or pass it on: `on_click: on_limit`.
A `View` or `Action` parameter of your own view cannot have a default value.

A call to an `Action` parameter must be the last step on its path through the action.
Pear runs the caller's action after your action ends,
because your action can still borrow the caller's data.
Make your own changes first, then call the action:

```pear
view ClearButton(mut items: List[String], on_clear: Action) {
  Button("Clear", disabled: len(items) == 0, on_click: fn() {
    items = []
    on_clear()
  })
}
```

Use `if` and `else` to choose one of two actions.

### Level 3: draw with Canvas

For custom WGSL shaders, textured triangles and native rendering extensions,
see [Draw with the GPU](gpu.md).

`Canvas` calls your `draw` function with a `Painter`. Use `rect`, `circle`,
`line` and `text` for simple shapes and labels. The point `(0, 0)` is the top left corner.
Give the canvas a `label`, or set `decorative: true` if it gives no information.

```pear
import std.ui.{ Painter, theme }

view Meter(level: Float, label: String) {
  Canvas(width: 240, height: 12, label: label, draw: fn(mut p: Painter) {
    p.rect(0, 0, 240, 12, theme.track, radius: 6)
    p.rect(0, 0, 240.0 * level, 12, theme.accent, radius: 6)
  })
}
```

A canvas with `decorative: true` needs no label. Screen readers ignore it:

```pear
import std.ui.{ Painter, theme }

view Dots() {
  Canvas(width: 40, height: 8, decorative: true, draw: fn(mut p: Painter) {
    p.circle(4, 4, 4, theme.muted)
    p.circle(20, 4, 4, theme.muted)
    p.circle(36, 4, 4, theme.muted)
  })
}
```

See [all three levels in one window](../examples/ui/components.pr).

#### Paths, gradients and images

Start a path with `begin_path()`. Use `move_to(x, y)` to start a contour and
`line_to(x, y)` for straight segments. A quadratic curve takes one control
point before its endpoint. A cubic curve takes two. `close_path()` connects
the last point to the start of the contour.

```pear
import std.ui.{ Painter, theme }

view Leaf() {
  Canvas(width: 96, height: 64, decorative: true, draw: fn(mut p: Painter) {
    p.save()
    p.translate(8, 8)
    p.begin_path()
    p.move_to(0, 44)
    p.quad_to(4, 0, 80, 0)
    p.cubic_to(72, 28, 52, 52, 0, 44)
    p.close_path()
    p.linear_gradient(0, 44, 80, 0, theme.accent, theme.surface)
    p.stroke(theme.accent, 2)
    p.clip()
    p.line(0, 44, 80, 0, theme.accent)
    p.restore()
  })
}
```

`fill(color)` uses the nonzero winding rule. `stroke(color, width)` draws
the outline. The default width is 1. `linear_gradient(x, y, x2, y2, first, finish)`
and `radial_gradient(x, y, radius, first, finish)` fill the path with two colors.
These operations keep the path until the next `begin_path()`.

`clip()` intersects the current clip with the path. `save()` and `restore()`
store and recover the clip, transform and blend mode, not the path. Use
`translate(x, y)`, `rotate(degrees)` (clockwise), `scale(x, y)` or
`transform(a, b, c, d, tx, ty)` to change the local coordinates for subsequent
draws. The matrix maps a point to `(a*x + c*y + tx, b*x + d*y + ty)`.
The transform must be invertible.

`image(x, y, width, height, columns, rows, rgba)` scales a bitmap to the
destination rectangle. Pass `Bytes` with four bytes per pixel in red, green,
blue, alpha order, left to right from the top row. Use straight alpha. For
example, `try Bytes.from_list([255, 0, 0, 255])` makes one opaque red pixel.
Prepare the bytes before the draw callback. Image bytes and text share the
1 MiB canvas limit.

Use `p.blend(ui.multiply)` with `import std.ui as ui`. Modes are `source_over`
(default), `multiply`, `screen`, `overlay`, `plus` and `erase`. They affect
earlier pixels in the same 2D layer, not the widgets behind it. A GPU draw
ends that layer. The next 2D draw starts a transparent layer.

Run `pear run examples/ui/painter.pr` to see [the complete example](../examples/ui/painter.pr).

## Animation

Hover, press and focus colors fade in 120 milliseconds by default.
A press shows at once. Set `animate_ms` in a style to change the time.
`animate_ms` also moves a widget smoothly to its new position and size:

```pear
import std.ui.{ Look, Style, theme }

let row = Style(padding: 8, radius: 6, animate_ms: 200,
  hover: Look(background: theme.surface))

view Messages(lines: List[String]) {
  Column(gap: 4) {
    for line in lines by line { Row(style: row) { Text(line) } }
  }
}
```

When a line is added at the top, the other rows slide down.
Animations run in the host. They do not run your view code.
If the user turns on reduced motion, every change is immediate,
and the text cursor does not blink.

## Performance

Most views need nothing special. Pear builds the widgets again on each change,
but the host keeps the last result. It repeats layout and drawing only for
widgets that changed. Hover, focus, scrolling and animation run no Pear code.

Use these tools only when a view is measurably slow:

| Problem | Tool |
| --- | --- |
| A list has many rows, such as a log with 10,000 lines. | `LazyColumn` |
| A part of the window is expensive to build and its inputs seldom change. | `cached view` |
| A cached view receives large data, such as a long list. | `ui.signal` |

`LazyColumn` builds only the rows near the visible area.
All rows have the same `row_height`. The block must contain exactly one `for`
loop over a `List`. Each pass of the loop is one row, however many widgets it adds.
Use a `Row` to put them side by side.

```pear
view Log(lines: List[String]) {
  LazyColumn(row_height: 24, label: "Log") {
    for line at i in lines {
      Row(gap: 8) {
        Text((i + 1).to_string())
        Text(line)
      }
    }
  }
}
```

A `cached view` reuses its last result while its inputs stay equal.
It cannot take `mut`, `View` or `Action` parameters, contain actions,
or call a function that reads a global variable.

```pear
cached view Total(count: Nat) {
  Text("Total: " + count.to_string())
}
```

A `Signal` holds a value and a version. A cached view compares the version,
not the value. Change a signal only with `ui.set`, in an action.

```pear
import std.ui as ui

cached view Names(names: ui.Signal[List[String]]) {
  Column(gap: 4) {
    for name in names.get() { Text(name) }
  }
}

view People() {
  var names = ui.signal(["Ana", "Ben"])
  Column(gap: 8) {
    Names(names)
    Button("Reset", on_click: fn() { ui.set(mut names, ["Ana"]) })
  }
}
```

See the [performance targets](performance.md#user-interface-targets).

## Accessibility

### What you get without work

- Each widget has a role, a name and a value. The host gives this information
  to the system screen reader through AccessKit.
- **Tab** moves to the next control in reading order. **Shift+Tab** moves back.
  A focus ring shows the focused control.
- **Enter** or **Space** selects a button, checkbox or switch.
  The arrow keys move a slider by one `step`. **Page Up** and **Page Down**
  move it by 10 steps. **Home** and **End** go to the limits.
- Text fields support selection, **Copy**, **Cut**, **Paste** and **Select All**.
- The theme follows the system dark mode, high contrast and reduced motion settings.

### Names

- `Input`, `Checkbox`, `Switch`, `Slider`, `Progress` and `Canvas` need a `label`.
  The program does not compile without it. A `Canvas` with `decorative: true`
  needs no label.
- `Input`, `Slider` and `Progress` do not draw the label. Also show it in a `Text`.
  See [Built-in widgets](#built-in-widgets).
- If the button text is short, add a `name`: `Button("+", name: "More pears")`.
- Give `Scroll` and `LazyColumn` a `label` when they hold a whole region.
- Use `Heading` with the correct `level` for titles.
- Use `Status` for a message that changes.
- Do not use color alone to give information.

### Check the window

A **headless** window needs no display. Open one with `headless: true`.
These functions read and control the last drawn frame:

| Function | Result |
| --- | --- |
| `ui.tree(window)` | What a screen reader receives, in reading order. Each item has `id`, `role`, `name`, `value`, `level`, `focused`, `x`, `y`, `width`, `height` and more. |
| <a id="check-with-uiaudit"></a>`ui.audit(window)` | Problems. Each item has `code`, `message` and `name`. |
| `ui.find(window, role, name)` | The ID of the node with exactly this role and name, or `0`. |
| `ui.click(mut window, id)` | Select the node. |
| `ui.type_text(mut window, id, text)` | Focus a text field and type. |
| `ui.press_key(mut window, "Tab")` | Send a key. Add `Shift+` for Shift. See [key names](#key-names). |
| `try ui.screenshot(window, "app.png")` | Write the frame to a PNG file. This needs a graphics adapter. The host tries a software adapter when it finds no GPU. |

Roles include `button`, `checkbox`, `switch`, `text_input`, `slider`,
`heading`, `status`, `progress`, `list`, `list_item` and `image`.
The audit codes are `missing-name`, `low-contrast`, `small-target`,
`duplicate-name`, `empty-heading`, `heading-skip` and `focusable-hidden`.
An empty audit does not prove that the window is accessible.
Also test with a keyboard and a screen reader.

<a id="key-names"></a>`ui.press_key` accepts these key names:
`Tab`, `Enter`, `Space`, `Escape`, `Backspace`, `Delete`,
`Left`, `Right`, `Up`, `Down` (or `ArrowLeft` and the other arrow names),
`Home`, `End`, `PageUp`, `PageDown`, `SelectAll`, `Copy`, `Cut`, `Paste`,
`WordLeft`, `WordRight`, `WordBackspace` and `WordDelete`.
An unknown name stops the program. There is no name for **Cmd+Enter** or
**Ctrl+Enter**, so a test cannot submit a `multiline` input.

### Test a window

```pear
import std.testing.{ assert, test }
import std.ui as ui

view Greet() {
  var name = ""
  var message = ""
  Column(gap: 8) {
    Column(gap: 4) {
      Text("Name")
      Input(mut name, label: "Name")
    }
    Button("Greet", on_click: fn() { message = "Hello, " + name })
    Status(message)
  }
}

fn redraw(mut window: ui.Ui) {
  ui.draw(mut window, view { Greet() })
}

@test("The window greets the user")
fn greets() {
  var window = try ui.open("Test", headless: true)
  redraw(mut window)
  let name = ui.find(window, "text_input", "Name")
  ui.type_text(mut window, name, "Ana")
  redraw(mut window)
  let greet = ui.find(window, "button", "Greet")
  ui.click(mut window, greet)
  redraw(mut window)
  try assert(ui.find(window, "status", "Hello, Ana") != 0)
  try assert(len(ui.audit(window)) == 0)
  ui.close(mut window)
}
```

- Draw again after each input. The action runs during that draw.
- Put the ID from `ui.find` in a `let` first.
  `ui.click(mut window, ui.find(window, ...))` uses `window` twice and gives `P204`.
- Use one `ui.draw` call for the window, as in `redraw`.
  Saved state belongs to that call. A different `ui.draw` call starts with new state.
- `var window = try ui.test(view { Greet() })` opens a headless window and
  draws once. Use it only to check the first frame.

A headless window always uses the light theme and reduced motion.
See [the accessibility test](../examples/ui/accessibility.pr) and
[how to run tests](testing.md).

## Run your own loop

`ui.run` is enough for most programs. Use your own loop to do work between frames:

```pear
import std.ui as ui

view Hello() { Text("Hello") }

var window = try ui.open("Hello", width: 480, height: 320)
while try ui.next(mut window) {
  ui.draw(mut window, view { Hello() })
}
ui.close(mut window)
```

`ui.next` waits until the window needs a new frame.
It returns `false` when the user closes the window.
In a headless window, `ui.next` does not wait. It returns `true` at once.
In a test, draw a fixed number of frames instead.
`ui.close` releases the window and all saved state at once.
Open and use windows only in the main task.
Only one window with a display can be open at a time.
Close it before you open the next one. Headless windows have no such limit.

## Platforms and limits

- `std.ui` supports macOS on arm64 and Linux on x86_64.
  On Linux, an automated check runs the window, the AT-SPI screen reader
  interface and the IBus input method on X11 under Xvfb, with software Vulkan.
  It does not check Wayland, spoken output, a real GPU or physical monitors.
- On macOS, a screen reader can reveal an item in a scroll area,
  but it gets no action to scroll by one page.
- The host is a Rust library. It uses winit, wgpu, taffy, parley and AccessKit.
  `pear run` loads it as a shared library. `pear compile` links it into the program.
  See [backends](backends.md#tools).
- There is no WebAssembly version. `pear compile --target wasm` stops with
  `std.ui requires a native target`. For a browser, use [HTTP routes](services.md).
- Text is plain. There are no rich text runs, links or images in text.
- There are no menus, dialogs, file pickers, tabs, tables or drag and drop.
  Use [`std.desktop`](standard-library.md#desktop) for native GTK or AppKit controls.
- A headless window always uses the light theme and reduced motion.
- One frame can have at most 65,536 widgets, 100,000 Canvas commands and
  16 MiB of text. One string, such as the value of a `Text`, can have at most 1 MiB.
  The text of one `Canvas` can also have at most 1 MiB.
- Views and blocks can nest at most 127 levels deep. Each view call and each
  child block `{ }` adds one level.
- Above a limit, the program stops with an error.
  Split a long text into lines and show them in a `LazyColumn`.

## Error codes

| Code | Problem | Fix |
| --- | --- | --- |
| `P610` | The view changes data, uses an effect, starts a task or uses `provide` while it builds. | Move the change into an action, or lend the value with `mut` to a widget. |
| `P611` | A view has a return type, uses `take`, or is declared inside another view. | Remove the return type or `take`. Declare views at the top level. |
| `P612` | A `cached view` has a `mut`, `View` or `Action` input, an action, an input that cannot be compared, or reads a global. | Pass plain values or a `ui.Signal`. Remove the action. |
| `P613` | Saved state clashes with another name, has no clear type, changes type, or holds a task or a one-call UI value. | Rename the variable, add a type such as `var names: List[String] = []`, or keep the value in the action. |
| `P614` | A child block, `View` or `Action` is in the wrong place. | Call `content()` and actions only where the message says. Give a child block only to a layout widget or a view with `content: View`. |
| `P615` | `try` or `return value` is in a view or an action, or `return`, `break` or `continue` in view code leaves an open layout or child block. | Use `match` in the action. Use `if` to leave out a widget. |
| `P616` | `at`, `mut` or `by` is outside a view loop, or a `LazyColumn` does not contain one `for` over a list. | Use these forms only in a view `for` loop. |
| `P617` | The root call has the wrong form. | Use `try ui.run(title, view { App() })`, `ui.draw(mut window, view { App() })` or `var window = try ui.test(view { App() })`. |
| `P618` | The program uses a view as a value or calls an internal UI function. | Call views only in a view. Use `ui.signal`, `get` and `ui.set` for signals. |
| `P619` | An action uses an effect that the view does not declare. | Add `uses Effect` to the view. |

This view changes data while it builds:

```pear
// Rejected: P610
view Visits(mut count: Nat) {
  count += 1
  Text("Visits: " + count.to_string())
}
```

Move the change into an action:

```pear
view Visits(mut count: Nat) {
  Column(gap: 8) {
    Text("Visits: " + count.to_string())
    Button("Visit", on_click: fn() { count += 1 })
  }
}
```

An action cannot use `try`:

```pear
// Rejected: P615
import std.files as files
import std.files.{ Files }

view Notes() uses Files {
  var note = ""
  Button("Save", on_click: fn() { try files.write("note.txt", note) })
}
```

An action that writes a file needs `uses Files` on the view:

```pear
// Rejected: P619
import std.files as files

view Notes() {
  var note = ""
  var message = ""
  Button("Save", on_click: fn() {
    match files.write("note.txt", note) {
      Ok(_) => { message = "Saved." }
      Err(error) => { message = "Could not save the note." }
    }
  })
}
```

`ui.run` can fail, so it needs `try`:

```pear
// Rejected: P617
import std.ui as ui

view Hello() { Text("Hello") }

ui.run("Hello", view { Hello() })
```
