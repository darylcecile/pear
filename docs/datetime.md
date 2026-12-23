# DateTime values

`DateTime` is a Pear class in the [prelude source](../stdlib/prelude.pr).
Its ordinary prototype methods call the [Temporal module](../stdlib/std/temporal.pr).
The class and its factory functions need no import.
Methods return new values. They do not change the receiver.

## Start with a date

```pear
let day = try datetime_utc(2024, 2, 28)
let meeting = try (try day.add_days(1)).with_time(9, 30)
let reminder = try meeting.add_minutes(-15)

log(try meeting.to_string())
log(try reminder.to_string())
log(try day.to_string())
```

The output is:

```text
2024-02-29T09:30:00.000Z
2024-02-29T09:15:00.000Z
2024-02-28T00:00:00.000Z
```

The original `day` stays unchanged.
`try` unwraps a successful result before the next method call.
Run the complete [example](../examples/datetime_values.pr):

```sh
pear run examples/datetime_values.pr
```

## Create a value

All factory functions can fail with `std.temporal.TimeError`.

| Factory | Meaning |
| --- | --- |
| `datetime(timestamp: String)` | Parse a UTC timestamp. |
| `datetime_now()` | Read the host's current wall-clock time. |
| `datetime_utc(year: Int, month: Int, day: Int)` | Create midnight on that UTC date. |
| `datetime_from_unix_milliseconds(value: Int)` | Validate milliseconds since the Unix epoch. |

Timestamps use `YYYY-MM-DDTHH:mm:ss.sssZ`.
Parsing also accepts UTC timestamps without the fractional part.
The calendar is proleptic Gregorian, with years 0000 through 9999.
Months run from 1 through 12.
Day limits depend on the month and leap year.
Leap-second fields are not supported.

Unix millisecond zero is `1970-01-01T00:00:00.000Z`.
Negative values represent earlier dates.
Do not pass a monotonic-clock reading as a Unix timestamp.

The low-level `DateTime(value)` constructor stores any `Int` without validation.
It is not a failing constructor.
Use the factories for ordinary application code.
The `unix_milliseconds` field is read-only.
The field and `to_unix_milliseconds()` expose the stored integer directly.
Calendar, comparison, and arithmetic methods validate raw values before use.
They reject values outside the supported years with `TimeError`.
This also applies to an unchecked value made with an explicit object copy.

## Read a value

| Method | Result |
| --- | --- |
| `to_string()` | UTC text with exactly three millisecond digits. |
| `to_unix_milliseconds()` | The stored `Int`, without additional validation. |
| `year()`, `month()`, `day()` | UTC calendar components as `Int`. |
| `hour()`, `minute()`, `second()`, `millisecond()` | UTC time components as `Int`. |

All methods except `to_unix_milliseconds()` can fail with `TimeError`.
Hours run from 0 through 23.
Minutes and seconds run from 0 through 59.
Milliseconds run from 0 through 999.

## Change a value

Each method below returns a new `DateTime` or fails with `TimeError`.

| Method | Meaning |
| --- | --- |
| `with_date(year, month, day)` | Replace the date. Preserve the time and milliseconds. |
| `with_time(hour, minute, second = 0, millisecond = 0)` | Replace the time. Preserve the date. |
| `add_days(amount)` | Add a signed number of fixed 24-hour UTC days. |
| `add_hours(amount)` | Add a signed number of hours. |
| `add_minutes(amount)` | Add a signed number of minutes. |
| `add_seconds(amount)` | Add a signed number of seconds. |
| `add_milliseconds(amount)` | Add a signed number of milliseconds. |
| `start_of_day()` | Return midnight on the same UTC date. |

All arguments in this table are `Int`.
Negative amounts subtract time.
Day, hour, minute, and second addition preserve the millisecond component.
Invalid replacement dates and times return errors. They do not roll into another month.
Arithmetic checks its bounds before multiplication or addition.
Even an extreme signed amount returns `TimeError`, not an integer overflow.

`start_of_day()` works before the epoch.
For Unix millisecond -1, it returns Unix millisecond -86400000, not zero.
Component conversion supplies the correct earlier calendar day.

## Compare values

These methods validate both values and can fail with `TimeError`.

| Method | Meaning |
| --- | --- |
| `is_before(other: DateTime)` | Return whether this value is earlier. |
| `is_after(other: DateTime)` | Return whether this value is later. |
| `same_day_as(other: DateTime)` | Compare the UTC year, month, and day. |
| `milliseconds_until(other: DateTime)` | Return `other` minus this value as an `Int`. |

A positive difference means that `other` is later.
A negative difference means that it is earlier.
Equal timestamps have a difference of zero.

## Handle invalid input

```pear
match datetime_utc(2023, 2, 29) {
  Ok(value) => log(try value.to_string())
  Err(error) => log(error.message)
}
```

This date is invalid because 2023 is not a leap year.
The supported range is `0000-01-01T00:00:00.000Z` through
`9999-12-31T23:59:59.999Z`, inclusive.

This API does not include local time zones, daylight-saving rules, locale
formatting, month/year arithmetic, nanoseconds, or a duration type hierarchy.

## Verify the example and methods

```sh
cargo test -p pear-backend --test stdlib utc_datetime_values
```

The focused test executes the example and DateTime methods through ORC, native
code, and WASI. It checks leap and year boundaries, pre-epoch values, signed
arithmetic limits, errors, chaining, and unchanged source values.
The clock factory has a one-sample roundtrip smoke check, not an exact-time assertion.
`datetime-values.json` retains the source, output, and executed public entries.
