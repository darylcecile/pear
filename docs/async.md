# Do two things at the same time

Put `async` before a call to start it without waiting for it.
Use `await` when you need the result.

For example, a page can read a title and an author at the same time.
Use a normal call if the next line needs the result immediately.

## Read two files

Use an empty directory. Make two small files:

```sh
printf 'The Moon' > title.txt
printf 'Mia' > author.txt
```

Save this program as `main.pr`:

```pear
import std.files.{read}

let title = async read("title.txt")
let author = async read("author.txt")

match await title {
  Ok(text) => log(text)
  Err(error) => log("Untitled")
}
match await author {
  Ok(text) => log(text)
  Err(error) => log("Unknown author")
}
```

```sh
pear run main.pr
```

Expect `The Moon`, then `Mia`. The order of the `await` lines sets the order
of the output. It does not tell you which read finished first.

`title` and `author` are task handles, not text. `await` gets the result.
It does not read the file again.

Delete a file and run the program again. One missing file does not stop
the other read.

| Missing file | First line | Second line |
| --- | --- | --- |
| Neither | `The Moon` | `Mia` |
| `title.txt` | `Untitled` | `Mia` |
| `author.txt` | `The Moon` | `Unknown author` |
| Both | `Untitled` | `Unknown author` |

## Choose how to call

| If you need to... | Use... |
| --- | --- |
| Get a result before you continue | `let text = try read(path)` |
| Start a read and do other work first | `let job = async read(path)` |
| Pass a read error to the caller | `let text = try await job` |
| Handle a read error and continue | `match await job { ... }` |
| Finish a set of calls before the next line | `scope { ... }` around the `async` calls |

You do not change the function. The same function works with and without `async`.

Methods and callbacks work too:

```pear
fn seven() -> Int { 7 }

let label = "  Moon  "
let callback = seven
let name = async label.trim()
let answer = async callback()

log(await name)    // Moon
log(await answer)  // 7
```

Write `async callback()`, not `async callback`. The parentheses make it a call.
Without them, Pear reports `P205`.
These short calls show the syntax. In your programs, use `async` for work
that waits or takes time.

`async` starts only the outer call. In `async save(make_title())`, your code
runs `make_title()` first. The task then runs `save`.

## Decide what an error does

An error stays with its task until you ask for the result. It does not stop
other tasks.

- `match await job` handles the error. The program continues.
- `try await job` passes the error on. If it leaves the function, script or
  `scope`, Pear asks the unfinished tasks in that group to stop. It waits for
  their cleanup, then reports the error.

If you do not await a task that fails, Pear reports its error at the end of
the group. You cannot lose an error because you ignored the handle.
If more than one of these tasks fails, Pear reports the error from the task that
finished first. That can be a different task from the one that started first.

An exported function needs `fails` if a task error can leave it:

```pear
import std.files.{Files, FileError, read}

export fn cover() -> String uses Files fails FileError {
  let title = async read("title.txt")
  let author = async read("author.txt")
  (try await title) + " by " + (try await author)
}

log(try cover())
```

Expect `The Moon by Mia`. Without `fails`, Pear reports `P302`.
If you handle both errors with `match`, you do not need `fails`.

## Know when the work ends

The function, method, callback or script that starts a call also waits for it.
Pear waits on every exit, even after an early `return` or an error.
A task cannot continue in the background after its function returns.

Add a `scope` to wait sooner:

```pear
fn greet(name: String) {
  log("Hello, " + name)
}

scope {
  async greet("Mia")
}
log("Everyone is here")
```

The closing brace waits for `greet`. Expect `Hello, Mia`, then `Everyone is here`.
Without the `scope`, the two lines can print in either order.

The last line of a function is its result, and a task cannot leave its function.
If the last line is `async greet(name)`, Pear reports `P206`. Put that call in a
`scope`:

```pear
fn greet(name: String) {
  log("Hello, " + name)
}

fn welcome(name: String) {
  scope { async greet(name) }
}

welcome("Mia")
```

## Share data

A task can read a value that you copy or lend to it. Only one task can change
a value at a time. The [ownership rules](language.md#04-ownership-and-borrows)
apply until you await the task or its group ends.

If a task borrows a value, that value must stay available until the task ends.
Await the task before the end of the block that owns the value. If the task
can outlive the value, Pear reports `P203` and names the value.

## Practice

Use the directory with `title.txt` and `author.txt`. Try each exercise before
you open the answer.

### 1. Start two reads

This program reads one file after the other. Start both reads before you wait
for either result. Keep the same output.

```pear
import std.files.{read}

let title = try read("title.txt")
let author = try read("author.txt")
log(title + " by " + author)
```

<details>
<summary>Answer</summary>

```pear
import std.files.{read}

let title = async read("title.txt")
let author = async read("author.txt")
log((try await title) + " by " + (try await author))
```

Expect `The Moon by Mia`.

</details>

### 2. Handle a missing file

Delete `author.txt` and run your answer. The program stops with a file error.
Change it to print `The Moon by Unknown author`.

<details>
<summary>Answer</summary>

```pear
import std.files.{read}

let title = async read("title.txt")
let author = async read("author.txt")
let name = match await author {
  Ok(text) => text
  Err(error) => "Unknown author"
}
log((try await title) + " by " + name)
```

A missing author no longer stops the program. A missing title still does.

</details>

### 3. Correct a borrow error

Run `pear check main.pr` on this program. Read the message, then correct the
program. It must print `60`.

```pear
class Photo {
  construct(width: Nat) { }
}

fn crop(mut photo: Photo, width: Nat) {
  photo.width = width
}

var photo = Photo(100)
let a = async crop(mut photo, 80)
let b = async crop(mut photo, 60)
await a
await b
log(photo.width)
```

<details>
<summary>Answer</summary>

Pear reports `P204`. Both tasks change the same photo. Finish the first change before you start
the second. Move `await a` up one line:

```pear
let a = async crop(mut photo, 80)
await a
let b = async crop(mut photo, 60)
await b
log(photo.width)
```

</details>

## Next steps

- Read the exact [task rules](language.md#06-concurrent-tasks).
- Serve several clients with [one task for each connection](services.md#serve-more-than-one-client).
- Check the [task and lock operations](standard-library.md#concurrency).
- Run the [complete examples](../examples/async/).
