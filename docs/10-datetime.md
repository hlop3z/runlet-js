# 10. `datetime` — dates & times done right 📅

[← Back to the guide](README.md)

Dates are sneaky. "The end of the month" is a different moment in Tokyo than in New York.
"One month after January 31" isn't February 31 (there's no such day!). `datetime` is the
robot's built-in tool for getting all of this **right** — and it's **always on**, no setup,
just like `$` (money) and `Decimal`.

> 🧭 It grew up and got its own name in the toolbox: **`$std.datetime`**.

## Make a `datetime`

```js
var d = $std.datetime.parse("2026-07-10T13:30:00Z"); // an ISO / RFC 3339 moment
var day = $std.datetime.parse("2026-07-10"); // just a day works too (becomes midnight UTC)
var ms = $std.datetime.parse(1783690200000); // or epoch milliseconds
var now = $std.datetime.now(); // right now (UTC)
var built = $std.datetime.from({ year: 2026, month: 7, day: 10 }); // from parts
$std.datetime("2026-07-10T13:30:00Z"); // calling $std.datetime(x) is the same as .parse(x)
```

`parse` takes standard date strings (exact rules in [What `parse` accepts](#what-parse-accepts))
or epoch millis, and always stores a **UTC instant** inside. It will **not** guess a
`07/10/2026`-style string (is that July 10th or October 7th? nobody agrees) — that throws, on
purpose, so you never get a silent wrong answer. Supported years are **0000–9999** (RFC 3339's
range), including the "no end date" sentinel `9999-12-31T23:59:59.999Z`.

### What `parse` accepts

| Form | Standard | Examples |
|---|---|---|
| Date | ISO 8601 complete calendar date | `2026-07-10`, `20260710` (midnight UTC) |
| Date | ISO 8601 week date / ordinal date | `2026-W28-5`, `2026W285`; `2026-191`, `2026191` (same day) |
| Date-time | RFC 3339 | `2026-07-10T13:30:00Z`, `2026-07-10 13:30:00.25+05:30`, `…t…z` |
| Date-time | ISO 8601 extended additions | `,` decimal sign `13:30:00,25Z`; hour-only offset `+02` |
| Date-time | ISO 8601 basic format | `20260710T133000Z`, `20260710T153000+0200`, `…+02` |
| Zoned date-time | RFC 9557 | `2026-07-10T15:30:00+02:00[Europe/Paris]` |

Rules:

- A date-time **must** carry an offset (`Z` or `±HH:MM`); without one the instant is ambiguous,
  so `2026-07-10T13:30:00` throws.
- One format per string: mixing basic and extended (`2026-07-10T133000Z`) throws, as ISO 8601
  requires. Reduced precision (`2026-07`, `13:30`), week/ordinal **date-times**
  (`2026-W28-5T10:00:00Z`) and expanded years (`+002026-…`) throw.
- Week and ordinal dates are read as their calendar day: week 53 and day 366 exist only in the
  years that have them (`2020-W53-1` works, `2021-W53-1` throws). Output is always `YYYY-MM-DD`.
- Fractions may have any number of digits; values are kept to the **millisecond** (finer digits
  truncate). A leap second `:60` reads as `:59`, as `java.time` and Temporal do.
- RFC 9557 `[Zone]` suffix (extended format only): the value comes back as a **view** in that
  zone. The offset must match the zone at that moment, or it throws — whether or not the zone is
  marked critical (`[!Zone]`). `Z` and `-00:00` mean "local offset unknown", so they never
  conflict. An unknown **critical** tag (`[!x-foo=bar]`) throws; an unknown elective tag is
  ignored. Numeric suffixes (`[+02:00]`) throw — a view is always an IANA zone. Zone names are
  case-sensitive (`Europe/Paris`, not `europe/paris`).

> 📅 Only have a day, like a birthday or an invoice date? `parse("2026-07-10")` still makes a
> **midnight-UTC instant**, which can land on the wrong day in another zone. Use
> [`date()`](#dates-without-a-time) for a plain calendar day instead.

> ⏱️ `$std.datetime.now()` is the one part that's turned **off** in the "deterministic" mode (where
> the same input must always give the same answer). Everything else keeps working — you just
> pass in the moment you care about.

## A `datetime` never changes 🔒

Every method gives you a **new** value; the one you had stays put. Great for avoiding bugs.

```js
var d = $std.datetime.parse("2026-07-10T00:00:00Z");
var next = d.add({ days: 1 });
d.day(); // 10  (unchanged!)
next.day(); // 11
```

## Read the pieces

```js
var d = $std.datetime.parse("2026-07-10T13:30:00Z");
d.year(); // 2026
d.month(); // 7   (1–12)
d.day(); // 10
d.hour(); // 13
d.weekday(); // 5   (ISO: 1 = Monday … 7 = Sunday, so 5 = Friday)
d.quarter(); // 3   (1–4)
d.day_of_year(); // 191
d.iso_week(); // { week: 28, week_year: 2026 }
d.days_in_month(); // 31
```

## Do calendar math

Add or subtract any mix of `years`, `months`, `weeks`, `days`, `hours`, `minutes`,
`seconds`, `ms`:

```js
var due = $std.datetime.parse(ctx.invoiced).add({ months: 1 }); // one month later
$std.datetime.parse(ctx.when).sub({ weeks: 2 }); // two weeks earlier
```

Months and years are **smart** about short months — Jan 31 + 1 month lands on the **last day
of February**, not an imaginary Feb 31:

```js
$std.datetime.from({ year: 2026, month: 1, day: 31 }).add({ months: 1 }).day(); // 28
```

On a timezone **view**, `years`/`months`/`weeks`/`days` move along that zone's **local calendar**
and keep the wall-clock time — "tomorrow at 09:00" stays 09:00 across a daylight-saving change —
while `hours`/`minutes`/`seconds`/`ms` are exact elapsed time (ISO 8601 / RFC 5545 semantics, as
in JavaScript's Temporal). If the result lands in a skipped hour it moves forward past the gap;
if it lands in a repeated hour it takes the earlier one.

```js
var paris = $std.datetime.parse("2026-03-28T09:00:00+01:00[Europe/Paris]");
paris.add({ days: 1 }).iso(); // "2026-03-29T09:00:00+02:00[Europe/Paris]"  (same wall clock)
paris.add({ hours: 24 }).iso(); // "2026-03-29T10:00:00+02:00[Europe/Paris]" (exactly 24h later)
```

### Durations as ISO 8601 strings

`add` and `sub` also take an ISO 8601 duration string, on a `datetime` and a `date`:

```js
$std.datetime.parse("2026-01-31T00:00:00Z").add("P1M").iso(); // "2026-02-28T00:00:00Z"
$std.datetime.parse(ctx.when).sub("PT90M"); // 90 minutes earlier
$std.datetime.date("2026-07-10").add("P1W").iso(); // "2026-07-17"
```

Grammar: an optional leading `-`, then `P`, then `nY nM nW nD`, then (for a time part) `T` and
`nH nM n.nS`, in that order — e.g. `P1Y2M3W4DT5H6M7.5S`. Years fold into months and weeks into
days, so the result is exactly the object form (`P1Y` ≡ `{ months: 12 }`). `sub("-P1D")` adds a day.

Also accepted, as ISO 8601 allows (these are pinned by tests):

- lowercase letters: `"p1d"` ≡ `"P1D"`;
- a comma as the decimal sign: `"PT0,5S"` ≡ `"PT0.5S"`;
- weeks together with other units: `"P1W2D"` is 9 days;
- a fraction on the last time unit, whichever it is: `"PT1.5H"` is 90 minutes.

Rejected with an `add:` / `sub:` error (never rounded):

- empty or malformed text: `"P"`, `"PT"`, `"1 month"`, `"P1M "` (surrounding spaces), friendly
  forms like `"1h 30m"`;
- a fraction on a calendar unit (`"P1.5D"`) or on a time unit that is not the last one
  (`"PT1.5H30M"`); fractions are allowed only on the last time unit (`"PT0.5S"`, `"PT1.5H"`);
- anything finer than a millisecond (`"PT0.0001S"`);
- a value too large to represent;
- a time part on a `date` (`"PT1H"` throws `a date has no time units`).

An argument that is neither a plain object nor a string (`add(5)`, `add(null)`, `add()`, a
`date`, a JS `Date`, a `Map`) throws
`add: delta must be a plain object or ISO 8601 duration string`.

Object values are checked the same way, never coerced (both types):

- `years`, `months`, `weeks`, `days` must be integers: `add({ days: 1.5 })`, `add({ days: "2" })`,
  `add({ days: NaN })`, `add({ days: null })` throw `add: days must be an integer`;
- `hours`, `minutes`, `seconds`, `ms` must be finite numbers (`add: hours must be a number`);
  fractions are fine (`{ hours: 1.5 }` is 90 minutes) as long as the total is whole milliseconds,
  else `add: duration finer than milliseconds` (`{ ms: 0.5 }`);
- a total too large to represent throws `add: duration out of range`.

### Snap to the start or end of a period

`day`, `week` (starts **Monday**), `month`, `quarter`, `year`:

```js
d.start_of("month").iso(); // "2026-07-01T00:00:00Z"
d.end_of("month").iso(); // "2026-07-31T23:59:59.999Z"
d.start_of("quarter"); // first instant of the calendar quarter
```

### Business days (weekends and holidays)

By default Saturday and Sunday are skipped. Holidays differ by country and company, so runlet
ships none: pass your own **calendar** as the last argument, `{ weekend?, holidays? }`.

```js
var D = $std.datetime;
var fri = D.parse("2026-07-10T00:00:00Z"); // a Friday
fri.add_business_days(1).weekday(); // 1 (the next Monday)
fri.weekday(); // 5 (ISO: 1 = Monday … 7 = Sunday)
fri.is_business_day(); // true

// Holidays: strings or dates. Monday the 13th is off, so Friday + 1 lands on Tuesday.
var cal = { holidays: ["2026-07-13", D.date("2026-12-25")] };
D.date("2026-07-10").add_business_days(1, cal).iso(); // "2026-07-14"

// A Friday/Saturday weekend (ISO weekdays: 1 = Monday … 7 = Sunday):
var gulf = { weekend: [5, 6] };
D.date("2026-07-09").add_business_days(1, gulf).iso(); // "2026-07-12" (Thursday → Sunday)
D.date("2026-07-12").is_business_day(gulf); // true

// Counting: the half-open range [start, end), like numpy's busday_count.
D.date("2026-07-06").business_days_between("2026-07-13"); // 5 (Mon..Fri, the end excluded)
D.date("2026-07-13").business_days_between("2026-07-06"); // -5 (other is earlier)
```

The same three methods work on a date and on a `datetime`:

- `add_business_days(n, cal?)`, `is_business_day(cal?)`, `business_days_between(other, cal?)`.
- On a `datetime` the calendar date is taken in its **view zone** (`in_zone`), and the
  **wall-clock time is kept**: 11:00 on Friday + 1 business day is 11:00 on the next business
  day. If that time does not exist (a DST gap), it moves forward, as `add({ days })` does.
  `business_days_between` takes this value's date in its view zone. Its `other` may be a date
  or a date-only string (`"2026-07-17"`), used as that calendar date as-is; a `datetime`, epoch
  ms or date-time string is mapped to its date in this value's view zone. So
  `D.parse("2026-07-10T15:00:00Z").in_zone("America/New_York").business_days_between("2026-07-17")`
  is `5`, the same as with `D.date("2026-07-17")`.
- Starting on a weekend or a holiday steps to the next business day when `n > 0` and to the
  previous one when `n < 0`: Saturday + 1 is Monday, Saturday − 1 is Friday.
- `add_business_days(0)` returns the value **unchanged**, even on a weekend.
- A holiday that falls on a weekend day changes nothing (it doesn't use up an extra day).
- There is no `is_weekend()`: which days are the weekend depends on the region, so ask
  `is_business_day(cal)` with your `cal.weekend`, or test `weekday()` yourself.
- Rules and limits (each throws): `n` must be an integer with `|n| <= 100000`
  (`add_business_days: |n| exceeds 100000`); `weekend` holds 0–6 distinct values 1–7 (all seven
  throws: `business calendar: weekend cannot be all 7 days`); at most 10000 `holidays`, each a
  calendar date: `YYYY-MM-DD`, `YYYYMMDD`, an ISO week date (`2026-W29-5`) or an ordinal date
  (`2026-191`) (a time throws); an unknown calendar key such as `holiday` throws.
- The math runs in Rust: adding steps day by day (bounded by the limits) and counting never
  walks the range, so even `0000-01-01` to `9999-12-31` is instant.

## How far apart? Compare?

```js
var a = $std.datetime.parse("2026-07-10T00:00:00Z");
var b = $std.datetime.parse("2026-07-08T00:00:00Z");
a.diff(b); // { total_ms, total_seconds, days: 2, hours, minutes, seconds }  (signed)
a.diff_in(b, "days"); // 2   (ms|seconds|minutes|hours|days|weeks: whole 24 h-based units; months|years: calendar)

a.gt(b); // true   (also: cmp / eq / lt / lte / gte)
a.is_between(b, a); // true   (inclusive)
```

### Calendar differences: `diff_span`

`diff_span(other, largest_unit?)` answers "how many years, months and days apart?" — the way a
person counts on a calendar. It returns `this − other` (same sign as `diff`) as a span:

```js
var D = $std.datetime;
var s = D.parse("2027-03-20T00:00:00Z").diff_span("2026-01-15T00:00:00Z", "years");
// { sign: 1, years: 1, months: 2, weeks: 0, days: 5, hours: 0, minutes: 0, seconds: 0, ms: 0,
//   iso: "P1Y2M5D" }
D.parse("2026-01-15T00:00:00Z").diff_span("2027-03-20T00:00:00Z", "years").iso; // "-P1Y2M5D"
D.parse("2026-07-10T13:00:00Z").diff_span("2026-07-08T00:00:00Z").iso; // "P2DT13H"
```

- `largest_unit` is `years|months|weeks|days|hours|minutes|seconds|ms` (default `days`); the
  smallest unit is always the millisecond. Any other unit throws `diff_span: unknown unit '…'`.
- Every field carries the sign. `iso` is the ISO 8601 duration: `"PT0S"` for zero, a leading `-`
  when negative, milliseconds as a fraction of the seconds (`"PT1.5S"`). With `largest_unit`
  `"weeks"` it can mix weeks and days (`"P1W2D"`): valid for Temporal and for runlet's own `add`,
  but a strict ISO 8601:2004 parser accepts `W` only on its own.
- **It round-trips on the same calendar:** adding `span.iso` to `other` **viewed in this value's
  zone** gives back exactly `this` (property-tested): `D.parse(other).in_zone(zone).add(span.iso)`,
  or plain `D.parse(other).add(span.iso)` when this value has no view. Only the receiver's zone
  counts — `other`'s zone is ignored — so `a.diff_span(b)` and `b.diff_span(a)` can differ by more
  than the sign when their views differ. Adding the span on a *different* calendar can miss: in the
  DST example below, the New York span is `P1D`, but `D.parse("2026-03-08T00:00:00-05:00").add("P1D")`
  (UTC calendar) is 24 hours later, one hour past `t`.
- The rules are JavaScript Temporal's `until`: whole months first (Jan 31 → Mar 31 is 2 months),
  then days; on a timezone **view** the calendar is that zone's, so calendar days follow the wall
  clock and the rest is exact time.
- `diff_in(other, "months" | "years")` is that component of `diff_span(other, unit)`.
- On a timezone view, instants in the last few days of year 9999 may throw
  `diff_span: … out of range`; without a view the whole range works, the `9999-12-31` sentinel included.

**Age** — use dates, and `diff_in(…, "years")`:

```js
var date = $std.datetime.date;
date("2026-07-09").diff_in("1990-07-10", "years"); // 35  (the day before the birthday)
date("2026-07-10").diff_in("1990-07-10", "years"); // 36
```

**The Feb 29 rule:** a year counted from Feb 29 completes on **Mar 1** in a common year, not on
Feb 28. So someone born on 2024-02-29 is 2 on 2027-02-28 (`P2Y11M30D`) and 3 on 2027-03-01, and
turns 4 on 2028-02-29. If your business rule says Feb 28, compare dates explicitly.

**`days` on a `datetime` is 24 hours; on a `date` it is calendar days.** Across a daylight-saving
change those differ:

```js
var t = D.parse("2026-03-09T00:00:00-04:00"); // New York midnight, after the clocks sprang forward
t.diff_in("2026-03-08T00:00:00-05:00", "days"); // 0      (only 23 hours passed)
t.diff_span("2026-03-08T00:00:00-05:00", "days").iso; // "PT23H"  (UTC calendar)
t.in_zone("America/New_York").diff_span("2026-03-08T00:00:00-05:00", "days").iso; // "P1D"
date("2026-03-09").diff_in("2026-03-08", "days"); // 1  (calendar days, no zone involved)
```

A `date` has `diff_span(other, unit?)` with `years|months|weeks|days` and `diff_in(other, unit)`
with the same units; a time unit throws `diff_span: unknown unit 'hours'`. Mixing a date and a
`datetime` throws (`diff_span: cannot mix a date and a datetime`).

> 🚫 There's no "is it in the past?" helper on purpose — that would secretly read the clock.
> Compare against `$std.datetime.now()` yourself when you mean "now".

## The big one: timezones 🌍

The value is always a UTC instant. Ask for a **view** in someone's timezone with
`in_zone("Area/City")` — the components, boundaries, and formatting resolve **there**, while the
underlying moment stays the same. This is the thing UTC-only tools simply can't do.

```js
var d = $std.datetime.parse("2026-07-15T12:00:00Z");
var tokyo = d.in_zone("Asia/Tokyo");
tokyo.hour(); // 21   (12:00 UTC is 21:00 in Tokyo)
tokyo.epoch_ms() === d.epoch_ms(); // true — it's the SAME moment, just read in Tokyo

// "End of this month, in the customer's timezone" — done right:
d.in_zone("America/New_York").end_of("month").iso();
```

A timezone name it doesn't recognize throws, so typos surface immediately. Names are
case-sensitive: `asia/tokyo` throws with a hint (`did you mean 'Asia/Tokyo'?`), because the name
travels into your output and other systems (Java, Python) reject a mis-cased one.

## Dates without a time

Some things are a **day**, not a moment: a birthday, a due date, an invoice date. For those use
`$std.datetime.date(...)`, which has no time and no zone, so it can never shift to the wrong day.

> **The rule: a date is a calendar day, a datetime is an instant. Convert explicitly.**

```js
var D = $std.datetime;
var d = D.date("2026-07-10"); // also "20260710", "2026-W28-5", "2026-191" or { year: 2026, month: 7, day: 10 }
d.weekday(); // 5 (Friday)
D.date("2024-01-31").add({ months: 1 }).iso(); // "2024-02-29" (clamped to the month end)
d.start_of("month").iso(); // "2026-07-01"   (week | month | quarter | year)
d.format("DD/MM/YYYY"); // "10/07/2026"
d.lt("2026-07-11"); // true  (compare with a date or a date string)
json({ due: d }, null); // { "due": "2026-07-10" }
```

A date's identity (for `unique`, `group_by`, equality) is its canonical `YYYY-MM-DD` string, by
design: two dates are the same exactly when their year, month and day match, as in ISO 8601 and
Temporal's `PlainDate`. However it was written (`20260710`, `2026-W28-5`), it is the same day.

- A date has the same readers as a `datetime` (`year`, `month`, `day`, `weekday`, `quarter`,
  `day_of_year`, `iso_week`, `days_in_month`) and `add`/`sub` with `years|months|weeks|days`.
  A time unit (`hours`, `minutes`, `seconds`, `ms`) throws: `add: a date has no time units`.
  Any other key (a typo like `day`) throws on both types: `add: unknown unit 'day'`.
- `date({ year: 2026, month: 7, day: 10, hour: 13 })` throws `date: unknown field 'hour'`: an
  object takes `year`, `month` and `day` only.
- `date("2026-07-10T00:00:00Z")` throws. A string with a time or offset is not a date, and
  nothing is ever cut off silently. Leading/trailing spaces throw too.
- `format` takes `YYYY YY MM DD`; `HH`, `mm`, `ss`, `SSS` throw.
- Comparing a date with a `datetime` throws, in both directions, with the method's name first
  (`eq: cannot mix a date and a datetime`). The one exception is `business_days_between` on a
  `datetime`, which takes a date as its calendar date (see business days above).

Convert on purpose, naming the zone, because one instant is different days in different places:

```js
var t = $std.datetime.parse("2026-07-10T02:00:00Z");
t.to_date().iso(); // "2026-07-10"  (UTC)
t.in_zone("America/New_York").to_date().iso(); // "2026-07-09"
t.to_date("Asia/Tokyo").iso(); // "2026-07-10"

D.date("2026-07-10").to_datetime("Asia/Tokyo").iso(); // "2026-07-10T00:00:00+09:00[Asia/Tokyo]"
D.date("2026-03-08").to_datetime("America/New_York", "02:30").iso();
// "2026-03-08T03:30:00-04:00[America/New_York]"  (02:30 doesn't exist that day: moves forward)
```

`to_datetime(zone?, time?)` gives midnight (or `"HH:mm"` / `"HH:mm:ss"`) in the zone, UTC when no
zone is given. A DST gap moves forward; a repeated hour takes the earlier one.

Errors start with the method you called (`to_datetime: invalid time '25:00' …`), and a `null`
zone is the same as leaving it out. `format` needs a string pattern; `format()` throws.

## Get your answer out

```js
d.iso(); // "2026-07-10T13:30:00Z"   (RFC 3339)
d.in_zone("Asia/Tokyo").iso(); // "2026-07-10T22:30:00+09:00[Asia/Tokyo]"  (RFC 9557)
d.unix(); // 1783690200               (epoch seconds)
d.epoch_ms(); // 1783690200000            (epoch milliseconds — the canonical value)
d.format("YYYY-MM-DD HH:mm:ss"); // "2026-07-10 13:30:00"  (numeric tokens only)
```

`format` tokens are plain **numbers** (no language-specific month names): `YYYY` `YY` `MM`
`DD` `HH` `mm` `ss` `SSS`; anything else is a literal.

Every string `iso()` produces parses back to **exactly** the same value — same instant, and for
a view the same zone. Offsets render as `±HH:MM`; a historic local-mean-time offset with seconds
(e.g. Paris before 1911) is rounded to the minute, and the `[Zone]` suffix lets `parse` recover
the exact instant.

And in `json(...)`, a `datetime` becomes its `iso()` string **automatically** — a view keeps its
zone:

```js
return json({ due: d, local: d.in_zone("Asia/Tokyo") }, null);
// -> { "due": "2026-07-10T13:30:00Z", "local": "2026-07-10T22:30:00+09:00[Asia/Tokyo]" }
```

## Cheat sheet 📝

- **Make:** `$std.datetime(x)` / `$std.datetime.parse(x)` / `$std.datetime.now()` / `$std.datetime.from({year,month,day,…}, zone?)`.
- **Read:** `year/month/day/hour/minute/second/millisecond`, `weekday` (1=Mon), `quarter`,
  `day_of_year`, `iso_week`, `days_in_month`.
- **Math:** `add({…})` / `sub({…})` (months/years clamp end-of-month; on a view, calendar units follow local time), `start_of/end_of("day|week|month|quarter|year")`,
  `add_business_days(n, cal?)`, `is_business_day(cal?)`, `business_days_between(o, cal?)` (also on
  dates; `cal = { weekend?: [6, 7], holidays?: [...] }`).
- **Compare:** `diff(o)` / `diff_in(o, unit)` / `diff_span(o, largest?)` (calendar, ISO 8601 `iso`), `cmp/eq/lt/lte/gt/gte`, `is_between(lo, hi)`.
- **Dates:** `$std.datetime.date(x)` → `year/month/day/weekday/…`, `add/sub({years,months,weeks,days})`,
  `start_of/end_of("week|month|quarter|year")`, `cmp/eq/lt/…/is_between`, `diff_span(o, largest?)`, `diff_in(o, "days|weeks|months|years")`, `iso()`, `format(p)`;
  convert with `to_datetime(zone?, time?)` and `datetime.to_date(zone?)`.
- **Zones:** `in_zone("Area/City")` → a view; `epoch_ms()` never changes.
- **Out:** `iso(zone?)` / `unix()` / `epoch_ms()` / `format(pattern, zone?)`; `json()` → `iso()` (lossless).

**Next:** [`text` — tidy strings the easy way →](12-text.md)

[← Back to the guide](README.md)
