# Build a user interface

Use `std.ui` to make a window from small components.
You describe what the window shows for the current data.
Pear updates the window when the data changes.

[First app](#your-first-app) · [Widgets](#widgets) · [Child blocks](#child-blocks) ·
[Components](#custom-components) · [State](#state) · [Lists](#lists) ·
[Styles](#styles) · [Accessibility](#accessibility) · [Tests](#test-without-a-display) ·
[More control](#more-control) · [Rules](#rules-for-views) · [Limits](#limits-and-platforms)

## Your first app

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
- Each call in the view adds a widget. The order of the calls is the order on the screen.
- `on_click` receives an **action**. The action runs when the user selects the button.
- `ui.run` opens the window. It returns when the user closes the window.

The block after `view` in `ui.run` must contain one view call.

## Widgets

You can use these names in a view without an import.

| Purpose | Widgets |
| --- | --- |
| Arrange | `Column`, `Row`, `Stack`, `Scroll`, `LazyColumn`, `Spacer`, `Divider` |
| Show | `Text`, `Heading`, `Status`, `Progress` |
| Input | `Button`, `Input`, `Checkbox`, `Switch`, `Slider` |
| Draw | `Canvas` |

[ui.pr](../stdlib/std/ui.pr) lists every argument and default.
Ignore the first two parameters there, `ui` and `site`. Pear supplies them.
If you declare a view with the same name, Pear uses your view.

Input widgets change your variable. Pass the variable with `mut`:

```pear
view Settings() {
  var name = ""
  var dark = false
  var volume = 0.5
  Column(gap: 8) {
    Input(mut name, label: "Name", hint: "Your name")
    Switch(mut dark, label: "Dark mode")
    Slider(mut volume, label: "Volume")
    Progress(volume, label: "Current volume")
  }
}
```

## Child blocks

A layout widget takes its children in a block.
You can use `if`, `match` and `for` in the block.

Your own view can also take a block. Add a parameter `content: View`.
Call `content()` where the children must appear.

```pear
view Section(title: String, content: View) {
  Column(gap: 8) {
    Heading(title, level: 2)
    content()
  }
}

view Page(signed_in: Bool) {
  Section("Account") {
    if signed_in { Text("Welcome back.") } else { Text("Sign in first.") }
  }
}
```

To pass a second block, use a named argument: `footer: view { Text("End") }`.

## Custom components

Start at level 1. Go to the next level only if you need it.

1. **Combine.** Put widgets in a view. Use `content: View` for children.
2. **Act.** Take a `mut` parameter to change the caller's data.
   Take an `Action` to report an event.
3. **Draw.** Use `Canvas` to draw shapes and text.

`Section` above is at level 1. This component is at level 2:

```pear
view Stepper(mut value: Nat, limit: Nat, on_limit: Action) {
  Button("More", disabled: value >= limit, on_click: fn() {
    value += 1
    if value == limit { on_limit() }
  })
}

view Order() {
  var pears = 0
  var message = ""
  Column(gap: 8) {
    Stepper(mut pears, limit: 6, on_limit: fn() { message = "The basket is full." })
    Status(message)
  }
}
```

Call `on_limit()` only in an action. You can also pass it on: `on_click: on_limit`.
A `View` or `Action` parameter of your own view cannot have a default value.

`Canvas` calls your function with a painter. The painter has `rect`, `circle`,
`line` and `text`. The point `(0, 0)` is the top left corner.

```pear
import std.ui.{ Painter, theme }

view Meter(level: Float) {
  Canvas(width: 200, height: 16, label: "Ripeness meter", draw: fn(mut p: Painter) {
    p.rect(0, 0, 200, 16, theme.track, radius: 8)
    p.rect(0, 0, 200.0 * level, 16, theme.accent, radius: 8)
  })
}
```

See [the complete component example](../examples/ui/components.pr).

## State

A `var` at the top level of a view is saved state.
It keeps its value while the component stays in the window.
Pear releases the value when the component goes away.
Two uses of the same view have separate state.

A `var` in a nested block is temporary. Each build creates it again.

Keep data in the parent if two components need it.
Pass it with `mut` to the component that changes it.

## Lists

```pear
import std.data as data

class Todo {
  var done: Bool = false
  construct(id: Nat, name: String) {}
}

view Todos(mut todos: List[Todo]) {
  Column(gap: 8) {
    for todo at i in mut todos by todo.id {
      Row(gap: 8) {
        Checkbox(mut todo.done, label: todo.name)
        Button("Remove " + todo.name, on_click: fn() { data.remove(mut todos, i) })
      }
    }
  }
}
```

- `mut todos` lets the row change its item.
- `at i` gives the index. It starts at 0.
- `by todo.id` gives the row a key. State and focus follow the key when rows move.

Each part is optional. These forms work only in a view.
Use a key if you can add, remove or sort rows. Each key must be different.
Do not use the index as a key.
See [the complete todo app](../examples/ui/todos.pr).

## Styles

Pass a `Style` to change the size, space or color of a widget.
A field that you do not set keeps the default of the widget.

```pear
import std.ui.{ Look, Style, theme }

let main_button = Style(padding_x: 16, radius: 8, animate_ms: 120,
  background: theme.accent, color: theme.on_accent,
  hover: Look(opacity: 0.9), press: Look(opacity: 0.7),
  focus: Look(border_color: theme.focus))
let delete_button = main_button with {
  background: theme.danger, color: theme.on_danger
}

view Choices(on_save: Action, on_delete: Action) {
  Row(gap: 8) {
    Button("Save", style: main_button, on_click: on_save)
    Button("Delete", style: delete_button, on_click: on_delete)
  }
}
```

Prefer `theme` colors. They follow the light, dark and high contrast settings.
The names are `background`, `surface`, `raised`, `text`, `muted`, `accent`,
`on_accent`, `danger`, `on_danger`, `border`, `focus` and `track`.
Use `ui.rgb(63, 112, 24)` for a fixed color.

`hover`, `press` and `focus` each take a `Look`. A look changes colors and
opacity, not size. `animate_ms` sets the time for a change, in milliseconds.
If the user asks for reduced motion, the change is immediate.
Looks and animations do not run your view code.

`align` places children across the layout. `justify` places them along it.
Use `0` for start, `1` for center, `2` for end, `3` for stretch
and `4` for equal space between children.

## Accessibility

Built-in widgets give screen readers a role, a name and a value.
You supply the name:

- `Input`, `Checkbox`, `Switch`, `Slider`, `Progress` and `Canvas` need a `label`.
  The program does not compile without it.
- Give each button a clear name. In a list, `Remove milk` is better than `Remove`.
- Use `Heading` for titles. Set `level` to show the structure.
- Use `Status` for a message that changes. A screen reader announces it.
- Set `decorative: true` on a `Canvas` that gives no information.
- Do not use color alone to give information.

The user can operate the built-in widgets with the keyboard.
**Tab** goes to the next control in reading order. **Shift+Tab** goes back.
**Enter** or **Space** selects a button. The arrow keys move a slider.

`ui.tree(window)` lists what a screen reader receives. Each item has a
`role`, `name`, `value`, `level` and `focused` field, and more.
`ui.audit(window)` lists problems. Each item has a `code`, `message` and `name`.
An empty list does not prove that the app is accessible.
Also test with a keyboard and a screen reader.

## Test without a display

A headless window needs no display. Open one with `headless: true`.

```pear
import std.testing.{ assert, test }
import std.ui as ui

view Greeting() {
  var name = ""
  var message = ""
  Column(gap: 8) {
    Input(mut name, label: "Name")
    Button("Greet", on_click: fn() { message = "Hello, " + name })
    Status(message)
  }
}

fn redraw(mut window: ui.Ui) {
  ui.draw(mut window, view { Greeting() })
}

@test("The app greets the user")
fn greets() {
  var window = try ui.open("Test", headless: true)
  redraw(mut window)
  for item in ui.tree(window) {
    if item.name == "Name" { ui.type_text(mut window, item.id, "Ana") }
  }
  redraw(mut window)
  ui.click(mut window, ui.find(window, "button", "Greet"))
  redraw(mut window)
  try assert(ui.find(window, "status", "Hello, Ana") != 0)
  try assert(len(ui.audit(window)) == 0)
  ui.close(mut window)
}
```

- `ui.find` takes a role and a name. It returns `0` if there is no match.
- `ui.click` and `ui.type_text` take the ID. `ui.press_key(mut window, "Tab")` sends a key.
- Draw again after each input. The action runs during that draw.
- Use one `ui.draw` call for the window, as in `redraw`.
  A different `ui.draw` call has different state.
- `ui.screenshot(window, "app.png")` writes the last frame to a file.

`ui.test(view { Greeting() })` opens a headless window and draws once.
Use it to check only the first screen.
See [the accessibility test](../examples/ui/accessibility.pr) and
[how to run tests](testing.md).

## More control

You do not need these features for most apps.

### Skip unchanged work

Pear can reuse a `cached view` if its inputs did not change.
A cached view cannot take `mut`, `View` or `Action` parameters.
It cannot contain actions.

```pear
cached view Total(count: Nat) {
  Text("Total: " + count.to_string())
}
```

A `Signal` holds a value and a version. Use it to pass large data to a cached
view. Pear then compares the version, not the data.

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

### Show a long list

`LazyColumn` builds only the rows near the visible area.
All rows have the same height. The block must contain one `for` loop over a list.

```pear
view Log(lines: List[String]) {
  LazyColumn(row_height: 24, label: "Log") {
    for line in lines { Text(line) }
  }
}
```

### Run your own event loop

Use this if you must do work between events.

```pear
import std.ui as ui

view Hello() { Text("Hello") }

var window = try ui.open("Hello", width: 480, height: 320)
while try ui.next(mut window) {
  ui.draw(mut window, view { Hello() })
}
ui.close(mut window)
```

`ui.next` waits for an event. It returns `false` when the user closes the window.
Use the main task for all window operations.

## How Pear handles an event

1. The user selects a button.
2. **Update pass.** Pear runs your view to find the action. It runs the action once.
3. **Build pass.** Pear runs your view again with the new data.
4. Pear compares the result with the last one. It draws only if something changed.

Thus, a view can run many times. An action runs once for each event.
When nothing happens, your code does not run.

## Rules for views

A view describes the window. Only an action can change data that the view
receives or saves, or use an effect such as a file.
This view is wrong. It would add 1 each time Pear builds it:

```pear
// Rejected: P610
view Visits(mut count: Nat) {
  count += 1
  Text("Visits: " + count.to_string())
}
```

Put the change in an action:

```pear
view Visits(mut count: Nat) {
  Column(gap: 8) {
    Text("Visits: " + count.to_string())
    Button("Visit", on_click: fn() { count += 1 })
  }
}
```

If an action uses an effect, declare the effect on the view with `uses`.
You cannot use `try` in a view or an action.
Use `match` in the action and show the error in a `Status`.
Errors about views have codes from `P610` to `P619`.

## Limits and platforms

- `std.ui` is for Linux on x86_64 and macOS on arm64.
- There is no WebAssembly version. For a browser, use [HTTP routes](services.md).
- Use windows only in the main task.
- Read [the needed packages](releases.md#ubuntu) and the
  [performance targets](performance.md#user-interface-targets).

Use [`std.desktop`](standard-library.md#desktop) for native GTK or AppKit controls.
