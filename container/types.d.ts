/**
 * Type definitions for the **runlet** sandbox.
 *
 * These describe the globals available inside the `handler(ctx)` function you
 * `POST /execute`. Keep this file beside your script and the shipped
 * `tsconfig.json` for editor autocomplete and type-checking out of the box.
 *
 * The bundled `tsconfig.json` already enables `checkJs`, so any top-level `.js`
 * script in this folder is checked automatically — just write your handler:
 * ```js
 * /** @type {Handler} *\/
 * function handler(ctx) {
 *   return json({ hi: ctx.name }, null);
 * }
 * ```
 * (No `/// <reference>` or `// @ts-check` needed; the tsconfig wires it up.)
 *
 * @remarks
 * **One namespace, `$std`.** Every built-in lives on the single {@link Std} namespace object —
 * value-utils (`$std.money`, `$std.decimal`, `$std.text`, `$std.datetime`, `$std.list`,
 * `$std.dict`), capabilities (`$std.io`, `$std.http`), the runtime stdlib
 * (`$std.crypto`, `$std.env`, `$std.secrets`), and the channels (`$std.json`, `$std.log`,
 * `$std.emit`). A curated few are also mirrored to bare globals for the highest-frequency calls:
 * `$` (= `$std.money`), `json`, `log`, and `emit` — each the *same object* as its `$std` member.
 *
 * **Capabilities are opt-in.** The box ships one built-in, enabled by its own
 * config: `$std.http` exists when `config.allowed_hosts` is non-empty.
 * Otherwise the member is `undefined` (e.g.
 * `typeof $std.http === "undefined"`). It is typed here as
 * always-present for convenient autocomplete; guard with `typeof` if a
 * capability is optional.
 * `$std.json`, `$std.money`, `$std.decimal`, `$std.datetime`, and `$std.crypto` are pure and
 * **always** available; `$std.env` / `$std.secrets` populate only when `config.sys` is set.
 *
 * `eval` and `Proxy` are removed before your `handler` runs, and `$std` is frozen.
 */

// ─────────────────────────────────────────────────────────────────────────────
// Response envelope
// ─────────────────────────────────────────────────────────────────────────────

/**
 * Builds the `{ data, error }` envelope your `handler` must return. The server
 * attaches `meta` and replies with `{ data, error, meta }`.
 *
 * Pass `null` for whichever side doesn't apply.
 *
 * @param data  The success payload (any JSON-serializable value, or `null`).
 * @param error The error payload (any JSON-serializable value, or `null`).
 *
 * @example
 * return json({ ok: true }, null);     // success
 * @example
 * return json(null, { message: "bad input" }); // failure
 */
type JsonFn = (data: unknown, error?: unknown) => string;

/**
 * Proposes a **tagged effect** — a structured thing your handler wants the platform to record or
 * act on, separate from its `return` value. Effects are surfaced on the response as an ordered
 * `effects: [{ kind, value }]` list, captured **even if your handler later throws** (so a
 * partial run keeps everything it emitted). "Logic proposes, the host disposes."
 *
 * @param kind  A required non-empty routing tag (e.g. `"decided"`, `"finding"`, `"email"`),
 *              at most 64 characters. The platform routes/governs by `kind`; it never
 *              interprets what it means.
 * @param value Any JSON-serializable value — opaque to the platform, passed through verbatim.
 *
 * @example
 * emit("decided", { tier: "tier-3", reason: "spend > 10k" }); // an audit/decision trail
 * @example
 * for (const m of mismatches) emit("finding", m); // itemized findings, kept even on a later throw
 */
type EmitFn = (kind: string, value: unknown) => void;

/**
 * A structured, leveled diagnostic logger — **diagnostics, not billing; lossy by design**. Unlike
 * {@link emit} (platform-facing effects the host always keeps), `log.*` is developer-facing:
 * level-filtered, capped per execution, and dropped under backpressure. Deliberately **not**
 * `console.log` — a stateless box behind a gateway cannot promise "prints to a stream you own".
 *
 * Each call takes a **Serilog-style message template** with `{name}` placeholders plus a properties
 * object; the entry keeps the template, the named properties, and the rendered message. Entries
 * come back inline on the response; where they go from there is **gateway policy**, and the script
 * never chooses a sink. Entries logged before a handler throws are still captured.
 *
 * @example
 * log.info("charged {user} {amount}", { user: 42, amount: "10.00" }); // → "charged 42 10.00"
 * @example
 * const l = log.with({ requestId }); // bound context on every entry from `l`
 * l.warn("retrying {attempt}", { attempt });
 */
interface Logger {
  /** Finest-grained tracing (below `debug`). */
  trace(template: string, properties?: Record<string, unknown>): void;
  /** Debugging detail (off in production by default). */
  debug(template: string, properties?: Record<string, unknown>): void;
  /** Normal operational events (the default level floor). */
  info(template: string, properties?: Record<string, unknown>): void;
  /** A warning that did not stop the run. */
  warn(template: string, properties?: Record<string, unknown>): void;
  /** An error condition. */
  error(template: string, properties?: Record<string, unknown>): void;
  /**
   * Derives a logger with **bound context** merged into every subsequent entry's properties
   * (Pino-style child). A per-call property overrides a bound key of the same name.
   */
  with(fields: Record<string, unknown>): Logger;
}

/**
 * The function the sandbox calls. Define `function handler(ctx) { ... }` in your
 * script; it receives the request's `context` and must return {@link json}`(...)`.
 *
 * @example
 * /** @type {Handler} *\/
 * function handler(ctx) {
 *   return json({ hello: ctx.name }, null);
 * }
 */
type Handler = (ctx: any) => string;

// ─────────────────────────────────────────────────────────────────────────────
// `Decimal` — exact number math · `$` / `money` — currency-safe money (always available)
// ─────────────────────────────────────────────────────────────────────────────

/** A value accepted anywhere an exact number is expected. */
type DecimalInput = number | string | Decimal;

/**
 * The rounding strategy for `Decimal.round`/`round_to` and `Money.round`. Adopts the
 * standard Java `RoundingMode` meaning, spelled snake_case:
 * - `"half_up"` — round half away from zero (the default; commercial rounding).
 * - `"half_even"` — banker's rounding (ties to the even neighbour), for ledgers.
 * - `"up"` / `"down"` — always away from / toward zero.
 * - `"ceil"` / `"floor"` — toward +∞ / −∞.
 */
type RoundingMode = "half_up" | "half_even" | "up" | "down" | "ceil" | "floor";

/**
 * An exact, arbitrary-precision decimal for **non-money** numbers (quantities, rates,
 * weights, percentages, ratios). JavaScript has no operator overloading, so arithmetic
 * is method-based and **immutable** — every operation returns a new `Decimal`. Backed by
 * the same engine that decodes Postgres `NUMERIC`, so it round-trips DB decimals without
 * precision loss. For currency use {@link Money} (`$`), which is currency-safe.
 *
 * @example
 * const total = $std.decimal("0.1").add("0.2");   // exact 0.3, not 0.30000000000000004
 * total.to_string();                         // "0.3"
 */
interface Decimal {
  /** Returns `this + other`. */
  add(other: DecimalInput): Decimal;
  /** Returns `this - other`. */
  sub(other: DecimalInput): Decimal;
  /** Returns `this * other`. */
  mul(other: DecimalInput): Decimal;
  /** Returns `this / other`. */
  div(other: DecimalInput): Decimal;
  /** Returns `-this`. */
  neg(): Decimal;
  /** Returns `|this|`. */
  abs(): Decimal;
  /** Rounds to `places` decimal places (default `0`) using `mode` (default `"half_up"`). */
  round(places?: number, mode?: RoundingMode): Decimal;
  /**
   * Rounds to the nearest multiple of `step` using `mode` (default `"half_up"`).
   * @example $std.decimal("2.03").round_to("0.05");   // 2.05  (cash rounding)
   */
  round_to(step: DecimalInput, mode?: RoundingMode): Decimal;
  /** `p` percent of the value: `this * p / 100`. */
  pct(p: DecimalInput): Decimal;
  /** The value constrained to the inclusive `[lo, hi]` range. */
  clamp(lo: DecimalInput, hi: DecimalInput): Decimal;
  /** The smaller of `this` and `other`. */
  min(other: DecimalInput): Decimal;
  /** The larger of `this` and `other`. */
  max(other: DecimalInput): Decimal;
  /** Compares: returns `-1` if `this < other`, `0` if equal, `1` if greater. */
  cmp(other: DecimalInput): number;
  /** `this === other`. */
  eq(other: DecimalInput): boolean;
  /** `this < other`. */
  lt(other: DecimalInput): boolean;
  /** `this <= other`. */
  lte(other: DecimalInput): boolean;
  /** `this > other`. */
  gt(other: DecimalInput): boolean;
  /** `this >= other`. */
  gte(other: DecimalInput): boolean;
  /** `true` if the value is exactly zero. */
  is_zero(): boolean;
  /** `true` if the value is less than zero. */
  is_negative(): boolean;
  /** `true` if the value is greater than zero. */
  is_positive(): boolean;
  /** The exact value as a decimal string (e.g. `"19.99"`). */
  toString(): string;
  /** The value as a JS `number` — may lose precision for large/long decimals. */
  to_number(): number;
  /** Serializes as the exact string value inside {@link json} / `JSON.stringify`. */
  toJSON(): string;
}

/** Creates a {@link Decimal} from a number, string, or another `Decimal`. */
interface DecimalFactory {
  (value?: DecimalInput): Decimal;
}

/** Exact-number factory (non-money). Always available. Distinct from `$` (money). */

/** An ISO 4217 currency code (e.g. `"USD"`, `"EUR"`, `"JPY"`). */
type CurrencyCode = string;

/** The self-describing shape a {@link Money} serializes to in {@link json} / `JSON.stringify`. */
interface MoneyJSON {
  /** The amount rounded half-up and padded to the currency's minor unit (e.g. `"19.99"`, `"5.00"`, JPY `"500"`). Use `amount()` for full precision. */
  amount: string;
  /** The ISO 4217 currency code. */
  currency: CurrencyCode;
  /** Integer minor units, currency-correct (USD `1999`, JPY `1000`, BHD `1234`). */
  minor_units: number;
}

/**
 * A currency-bound money value — **safe by construction**. Arithmetic only combines the
 * **same** currency (no implicit FX), precision follows the currency's ISO 4217 minor unit
 * (USD 2 places, JPY 0, BHD 3), and splitting is penny-safe. Immutable: every op returns a
 * new `Money`. Use {@link Decimal} for non-money numbers.
 *
 * @example
 * const total = $("100.00", "USD").add_pct(8.25);   // 108.25 USD (tax)
 * total.allocate_to(3);                              // [36.09, 36.08, 36.08], sums exactly
 */
interface Money {
  /** Returns `this + other` (same currency; else throws). */
  add(other: Money): Money;
  /** Returns `this - other` (same currency; else throws). */
  sub(other: Money): Money;
  /** Returns `this * scalar`. Multiplying money by money throws. */
  mul(scalar: DecimalInput): Money;
  /**
   * Divides by a scalar → `Money`, or by same-currency money → a dimensionless
   * {@link Decimal} ratio (margin/variance/growth). Cross-currency division throws.
   */
  div(other: DecimalInput | Money): Money | Decimal;
  /** Returns `-this`. */
  neg(): Money;
  /** Returns `|this|`. */
  abs(): Money;
  /** `p` percent of the amount, rounded to the currency precision (e.g. tax). */
  pct(p: DecimalInput): Money;
  /** The amount increased by `p` percent, rounded to the currency precision (tax/markup). */
  add_pct(p: DecimalInput): Money;
  /** The amount decreased by `p` percent, rounded to the currency precision (discount). */
  sub_pct(p: DecimalInput): Money;
  /** Rounds to the currency's minor unit using `mode` (default `"half_up"`). */
  round(mode?: RoundingMode): Money;
  /**
   * Converts to currency `to` at a caller-supplied `rate` (1 unit of this currency = `rate` units
   * of `to`; runlet holds no FX rates), rounded to `to`'s minor unit using `mode` (default
   * `"half_up"`). Pass the rate as a string for an exact value. Throws `convert: ...` if the rate
   * is not a finite number greater than 0, `to` is this currency or unknown, or `mode` is unknown.
   */
  convert(to: CurrencyCode, rate: DecimalInput, mode?: RoundingMode): Money;
  /**
   * Splits the amount by `weights` so the shares sum to the total **exactly** (largest-remainder /
   * Hamilton method; leftover minor units go to the largest remainders, ties by input order).
   * @example $("0.05", "USD").allocate([70, 30]);   // [0.04, 0.01]
   */
  allocate(weights: number[]): Money[];
  /** Equal penny-safe split into `n` shares (sums to the total exactly). */
  allocate_to(n: number): Money[];
  /** Alias of {@link allocate_to}. */
  split(n: number): Money[];
  /** Compares same-currency amounts: `-1` / `0` / `1` (cross-currency throws). */
  cmp(other: Money): number;
  /** `this === other` (same currency). */
  eq(other: Money): boolean;
  /** `this < other` (same currency). */
  lt(other: Money): boolean;
  /** `this <= other` (same currency). */
  lte(other: Money): boolean;
  /** `this > other` (same currency). */
  gt(other: Money): boolean;
  /** `this >= other` (same currency). */
  gte(other: Money): boolean;
  /** `true` if the amount is exactly zero. */
  is_zero(): boolean;
  /** `true` if the amount is negative. */
  is_negative(): boolean;
  /** `true` if the amount is positive. */
  is_positive(): boolean;
  /** Integer minor units for a payment API (USD `1999`, JPY `1000` — zero-decimal-correct). */
  to_minor(): number;
  /** The amount as a currency-less {@link Decimal}. */
  amount(): Decimal;
  /** The ISO 4217 currency code. */
  currency(): CurrencyCode;
  /** Locale-neutral `CODE amount`, padded to the ISO 4217 minor unit, e.g. `"USD 5.00"`; localize in your frontend (e.g. `Intl.NumberFormat`). */
  format(): string;
  /** The amount rounded half-up and padded to the currency's minor unit, currency omitted (e.g. `"19.99"`); use `amount()` for full precision. */
  to_string(): string;
  /** Same as {@link to_string} (rounded half-up, padded to the minor unit). */
  toString(): string;
  /** The amount (rounded half-up to the minor unit) as a lossy JS `number`; use `amount()` for full precision. */
  to_number(): number;
  /** Serializes as {@link MoneyJSON} inside {@link json} / `JSON.stringify`. */
  toJSON(): MoneyJSON;
}

/**
 * Creates a {@link Money} value. `$` and `money` are the same constructor. The currency
 * resolves through a cascade: the explicit `currency` argument, else the per-request
 * `config.currency`, else the operator `default_currency`; if none is set, construction throws.
 *
 * @example
 * const price = $("19.99", "USD");   // explicit currency
 * const tax = $("19.99").pct(8.25);  // currency from config.currency / default
 */
interface MoneyFactory {
  (amount: DecimalInput | Money, currency?: CurrencyCode): Money;
}

/** Money factory (currency-bound). Always available. Same as {@link money}. */
/** Money factory (currency-bound). Always available. Same as {@link $}. */

// ─────────────────────────────────────────────────────────────────────────────
// `datetime` — immutable UTC instant + timezone-aware views (always available)
// ─────────────────────────────────────────────────────────────────────────────

/** A value accepted anywhere a {@link DateTime} is expected: an RFC 3339 / RFC 9557 / ISO 8601
 * (basic or extended) date or date-time string, epoch milliseconds, or an existing {@link DateTime}. */
type DateTimeInput = string | number | DateTime;

/** The period unit for {@link DateTime.start_of} / {@link DateTime.end_of}. Weeks start Monday (ISO). */
type DateTimeUnit = "day" | "week" | "month" | "quarter" | "year";

/** The unit for {@link DateTime.diff_in}: whole fixed-length units (`days` = 24 h), or the calendar
 * `months` / `years` component of {@link DateTime.diff_span}. */
type DateTimeDiffUnit = "ms" | "seconds" | "minutes" | "hours" | "days" | "weeks" | "months" | "years";

/** The largest unit of a {@link Span}. A {@link PlainDate} takes only `years|months|weeks|days`. */
type SpanUnit = "years" | "months" | "weeks" | "days" | "hours" | "minutes" | "seconds" | "ms";

/**
 * A calendar difference `this - other`, from {@link DateTime.diff_span} / {@link PlainDate.diff_span}
 * (jiff / Temporal `until`). Every field carries the sign. Invariant, on the receiver's calendar:
 * `other` viewed in the receiver's zone (no view for a plain value or a {@link PlainDate}), plus
 * `span.iso`, equals `this`. `other`'s own zone is ignored.
 */
interface Span {
  /** `-1`, `0` or `1`. */
  sign: number;
  years: number;
  months: number;
  weeks: number;
  days: number;
  hours: number;
  minutes: number;
  seconds: number;
  ms: number;
  /** The ISO 8601 duration: `"P1Y2M5D"`, `"-P3D"`, `"PT1.5S"`, `"PT0S"` for zero. */
  iso: string;
}

/** Calendar/clock parts for {@link DateTimeFactory.from}. `month` is 1–12, `day` 1–31. */
interface DateTimeParts {
  year: number;
  month: number;
  day: number;
  hour?: number;
  minute?: number;
  second?: number;
  millisecond?: number;
}

/**
 * A shift for {@link DateTime.add} / {@link DateTime.sub}. `years`/`months` are calendar units
 * (end-of-month-clamped: Jan 31 + 1 month → Feb 28/29); the rest are fixed-length.
 * Any other key (a typo such as `day`) throws `add: unknown unit 'day'`. Calendar units must be
 * integers (`add: days must be an integer`); clock units must be finite numbers summing to whole
 * milliseconds (`add: hours must be a number`, `add: duration finer than milliseconds`). Only a
 * plain object is a delta: a `Date`, `Map` or date/datetime value throws.
 */
interface DateTimeDelta {
  years?: number;
  months?: number;
  weeks?: number;
  days?: number;
  hours?: number;
  minutes?: number;
  seconds?: number;
  ms?: number;
}

/** The gap between two instants, from {@link DateTime.diff}. */
interface DateTimeDiff {
  /** Signed total milliseconds (`this - other`). */
  total_ms: number;
  /** Signed total seconds. */
  total_seconds: number;
  /** Whole days in the absolute gap. */
  days: number;
  /** Remaining whole hours (0–23). */
  hours: number;
  /** Remaining whole minutes (0–59). */
  minutes: number;
  /** Remaining whole seconds (0–59). */
  seconds: number;
}

/** ISO-8601 week number and its week-numbering year (which may differ from the calendar year). */
interface IsoWeek {
  /** ISO week number (1–53). */
  week: number;
  /** ISO week-numbering year. */
  week_year: number;
}

/**
 * An immutable date-time — a **canonical UTC instant** with chainable, snake_case methods. Every
 * operation returns a new value; the receiver is never mutated. A zoned *view* from
 * {@link in_zone} re-interprets components, period boundaries, and formatting in an IANA timezone
 * while the underlying instant (and {@link epoch_ms}) stays the same. Serializes to its RFC 3339
 * UTC (`Z`) string inside {@link json} / `JSON.stringify`.
 *
 * @example
 * const due = $std.datetime.parse(ctx.invoiced).add({ months: 1 }).end_of("month");
 * due.in_zone("America/New_York").format("YYYY-MM-DD HH:mm"); // month-end in the customer's zone
 */
interface DateTime {
  /** Calendar year (e.g. `2026`). */
  year(): number;
  /** Month, 1–12. */
  month(): number;
  /** Day of month, 1–31. */
  day(): number;
  /** Hour, 0–23. */
  hour(): number;
  /** Minute, 0–59. */
  minute(): number;
  /** Second, 0–59. */
  second(): number;
  /** Millisecond, 0–999. */
  millisecond(): number;
  /** ISO weekday: 1 = Monday … 7 = Sunday. */
  weekday(): number;
  /** Calendar quarter, 1–4. */
  quarter(): number;
  /** Day of the year, 1–366. */
  day_of_year(): number;
  /** ISO-8601 week `{ week, week_year }`. */
  iso_week(): IsoWeek;
  /** Number of days in this value's month (28–31). */
  days_in_month(): number;
  /** A new instant shifted forward by `delta` (a unit object, or an ISO 8601 duration string such as `"P1M"` / `"-PT90M"`): calendar units (`years`/`months` clamp end-of-month, `weeks`/`days`) on this view's local calendar keeping wall-clock time, then clock units as exact time. */
  add(delta: DateTimeDelta | string): DateTime;
  /** A new instant shifted backward by `delta`. */
  sub(delta: DateTimeDelta | string): DateTime;
  /** The signed gap `this - other` broken into fields (accepts a value or epoch millis). */
  diff(other: DateTimeInput): DateTimeDiff;
  /** The signed count of whole `unit`s in `this - other` (truncated toward zero; `days` are 24 h). `months` / `years` are the calendar component of {@link diff_span}. */
  diff_in(other: DateTimeInput, unit: DateTimeDiffUnit): number;
  /** The calendar difference `this - other` with `largest_unit` (default `"days"`) as its largest unit, on this view's zone calendar (UTC without a view); `other`'s own zone is ignored, so `a.diff_span(b)` and `b.diff_span(a)` can differ beyond the sign when their views differ. On the same calendar it round-trips: `datetime(other).in_zone(zone).add(span.iso)` equals this instant, where `zone` is this view's zone (plain `datetime(other).add(span.iso)` without a view). */
  diff_span(other: DateTimeInput, largest_unit?: SpanUnit): Span;
  /** The first instant of the `unit` containing this value (in the view zone; weeks start Monday). */
  start_of(unit: DateTimeUnit): DateTime;
  /** The last instant of the `unit` containing this value (in the view zone). */
  end_of(unit: DateTimeUnit): DateTime;
  /** `true` on a Saturday or Sunday (in the view zone). Always Sat/Sun: it ignores any {@link BusinessCalendar}. */
  is_weekend(): boolean;
  /** `true` when this value's date (in the view zone) is neither a weekend day nor a holiday of `cal` (default: Sat/Sun weekend, no holidays). */
  is_business_day(cal?: BusinessCalendar): boolean;
  /**
   * Shifts by `n` business days of `cal` (negative `n` goes backward), taking the date in the view
   * zone and keeping the wall-clock time (a DST gap moves forward). Starting on a weekend or holiday
   * steps to the next (or previous) business day in the direction of `n`; `n = 0` returns this value
   * unchanged, even on a weekend. `n` must be an integer with `|n| <= 100000`.
   */
  add_business_days(n: number, cal?: BusinessCalendar): DateTime;
  /**
   * Business days of `cal` in the half-open range `[min, max)` of the two dates; negative when
   * `other` is earlier. This value's date is taken in its view zone. A {@link PlainDate} or a
   * date-only string (`"2026-07-17"` / `"20260717"`) is used as that calendar date directly; a
   * datetime, epoch ms or date-time string is mapped to its date in this value's view zone.
   */
  business_days_between(other: DateTimeInput | PlainDate, cal?: BusinessCalendar): number;
  /** Compares by instant: `-1` if `this < other`, `0` if equal, `1` if greater. */
  cmp(other: DateTimeInput): number;
  /** `this === other` by instant. */
  eq(other: DateTimeInput): boolean;
  /** `this < other` by instant. */
  lt(other: DateTimeInput): boolean;
  /** `this <= other` by instant. */
  lte(other: DateTimeInput): boolean;
  /** `this > other` by instant. */
  gt(other: DateTimeInput): boolean;
  /** `this >= other` by instant. */
  gte(other: DateTimeInput): boolean;
  /** `lo <= this <= hi`, inclusive, by instant. */
  is_between(lo: DateTimeInput, hi: DateTimeInput): boolean;
  /**
   * A zoned **view** over the same instant: components, boundaries, and {@link format} / {@link iso}
   * resolve in `zone` (an IANA name like `"America/New_York"`). {@link epoch_ms} is unchanged. An
   * unknown zone throws.
   */
  in_zone(zone: string): DateTime;
  /** RFC 3339 — UTC `Z` by default; for this view's zone (or the given `zone`), its offset plus the RFC 9557 `[zone]` suffix. Always parses back to the same value. */
  iso(zone?: string): string;
  /** Epoch seconds (floored). */
  unix(): number;
  /** Epoch milliseconds — the canonical value, unaffected by any view zone. */
  epoch_ms(): number;
  /**
   * Formats with locale-neutral **numeric** tokens — `YYYY YY MM DD HH mm ss SSS`; any other
   * character is a literal. No locale-language month/day names. Renders in `zone` (or this view's).
   * @example dt.format("YYYY-MM-DD HH:mm:ss"); // "2026-07-10 13:30:00"
   */
  format(pattern: string, zone?: string): string;
  /** Serializes as {@link iso} inside {@link json} / `JSON.stringify` (a view keeps its `[zone]`). */
  toJSON(): string;
  /** The RFC 3339 UTC (`Z`) string. */
  toString(): string;
  /**
   * The calendar date this instant falls on, in `zone` (else this view's zone, else UTC). Explicit
   * on purpose: the same instant is a different date in different zones.
   * @example $std.datetime("2026-07-10T02:00:00Z").to_date("America/New_York").iso(); // "2026-07-09"
   */
  to_date(zone?: string): PlainDate;
}

/**
 * A business calendar you supply for the business-day methods (runlet ships no holiday data).
 * Omitted, it means a Saturday/Sunday weekend and no holidays. An unknown key throws.
 *
 * @example
 * const cal = { weekend: [5, 6], holidays: ["2026-12-25", $std.datetime.date("2027-01-01")] };
 */
interface BusinessCalendar {
  /** ISO weekdays (1 = Monday … 7 = Sunday) that are not business days: 0–6 distinct values, default `[6, 7]`. */
  weekend?: number[];
  /** Non-business dates, at most 10000. A holiday on a weekend day changes nothing. */
  holidays?: Array<string | PlainDate>;
}

/** A value accepted where a {@link PlainDate} is expected: a `YYYY-MM-DD` / `YYYYMMDD` string,
 * `{ year, month, day }`, or a {@link PlainDate}. A string with a time or offset throws, and so does
 * any other object key (`date: unknown field 'hour'`). */
type PlainDateInput = string | { year: number; month: number; day: number } | PlainDate;

/** The period unit for {@link PlainDate.start_of} / {@link PlainDate.end_of}. Weeks start Monday (ISO). */
type PlainDateUnit = "week" | "month" | "quarter" | "year";

/** A shift for {@link PlainDate.add} / {@link PlainDate.sub}: calendar units only (integers). A clock key throws. */
interface PlainDateDelta {
  years?: number;
  months?: number;
  weeks?: number;
  days?: number;
}

/**
 * An immutable calendar day (year, month, day) with no time and no zone. A date is a calendar day,
 * a datetime is an instant: convert explicitly with {@link PlainDate.to_datetime} / {@link DateTime.to_date};
 * comparing the two throws (`eq: cannot mix a date and a datetime`). Years 0000–9999.
 *
 * @example
 * const d = $std.datetime.date("2024-01-31").add({ months: 1 }); // 2024-02-29 (clamped)
 */
interface PlainDate {
  /** Calendar year (e.g. `2026`). */
  year(): number;
  /** Month, 1–12. */
  month(): number;
  /** Day of month, 1–31. */
  day(): number;
  /** ISO weekday: 1 = Monday … 7 = Sunday. */
  weekday(): number;
  /** Calendar quarter, 1–4. */
  quarter(): number;
  /** Day of the year, 1–366. */
  day_of_year(): number;
  /** ISO-8601 week `{ week, week_year }`. */
  iso_week(): IsoWeek;
  /** Number of days in this date's month (28–31). */
  days_in_month(): number;
  /** Adds calendar units (months/years clamp to the end of the month), as an object or an ISO 8601 duration string like `"P1W"`. A clock key or time part throws. */
  add(delta: PlainDateDelta | string): PlainDate;
  /** Subtracts calendar units. A clock key throws. */
  sub(delta: PlainDateDelta | string): PlainDate;
  /** The first day of the week (Monday), month, quarter or year. */
  start_of(unit: PlainDateUnit): PlainDate;
  /** The last day of the week (Sunday), month, quarter or year. */
  end_of(unit: PlainDateUnit): PlainDate;
  /** The calendar difference `this - other` in `years|months|weeks|days` (default `"days"`); `other.add(span.iso)` gives back this date. Throws for a {@link DateTime}. */
  diff_span(other: PlainDate | string, largest_unit?: "years" | "months" | "weeks" | "days"): Span;
  /** One component of {@link diff_span}`(other, unit)`: whole calendar `days` / `weeks` / `months` / `years` (an age: `today.diff_in(birthday, "years")`). */
  diff_in(other: PlainDate | string, unit: "years" | "months" | "weeks" | "days"): number;
  /** `true` when this date is neither a weekend day nor a holiday of `cal` (default: Sat/Sun weekend, no holidays). */
  is_business_day(cal?: BusinessCalendar): boolean;
  /**
   * The date `n` business days of `cal` away (negative `n` goes backward). Starting on a weekend or
   * holiday steps to the next (or previous) business day in the direction of `n`; `n = 0` returns
   * this date unchanged, even on a weekend. `n` must be an integer with `|n| <= 100000`.
   * @example $std.datetime.date("2026-07-09").add_business_days(1, { weekend: [5, 6] }).iso(); // "2026-07-12"
   */
  add_business_days(n: number, cal?: BusinessCalendar): PlainDate;
  /** Business days of `cal` in the half-open range `[min, max)` of the two dates (like numpy `busday_count`); negative when `other` is earlier. Throws for a {@link DateTime}. */
  business_days_between(other: PlainDate | string, cal?: BusinessCalendar): number;
  /** Three-way compare with a date or date string: `-1`, `0` or `1`. Throws for a {@link DateTime}. */
  cmp(other: PlainDate | string): number;
  eq(other: PlainDate | string): boolean;
  lt(other: PlainDate | string): boolean;
  lte(other: PlainDate | string): boolean;
  gt(other: PlainDate | string): boolean;
  gte(other: PlainDate | string): boolean;
  /** `lo <= this <= hi` (inclusive). */
  is_between(lo: PlainDate | string, hi: PlainDate | string): boolean;
  /**
   * Midnight (or `time`, `"HH:mm"` / `"HH:mm:ss"`) on this date in `zone` (else UTC), as a
   * {@link DateTime} (a zoned view when `zone` is given). A DST gap moves forward; a fold takes the
   * earlier time.
   */
  to_datetime(zone?: string, time?: string): DateTime;
  /** The canonical `YYYY-MM-DD` string; parses back to the same date. */
  iso(): string;
  /** Formats with the numeric tokens `YYYY YY MM DD`; a clock token (`HH mm ss SSS`) throws. */
  format(pattern: string): string;
  /** Serializes as {@link iso} inside {@link json} / `JSON.stringify`. */
  toJSON(): string;
  /** The `YYYY-MM-DD` string. */
  toString(): string;
}

/**
 * The `datetime` factory (always available). Callable as `$std.datetime(input)` (≡ {@link parse}) plus
 * named constructors. Parsing normalizes to a UTC instant; ambiguous locale strings like
 * `"07/10/2026"` are **not** guessed — they throw.
 *
 * @example
 * $std.datetime("2026-07-10T13:30:00Z");        // parse RFC 3339
* $std.datetime.from({ year: 2026, month: 7, day: 10 }, "Asia/Tokyo"); // parts in a zone
 */
interface DateTimeFactory {
  (input: DateTimeInput): DateTime;
  /** The current instant (UTC). Removed under the deterministic profile. */
  now(): DateTime;
  /** Parses RFC 3339, RFC 9557 (`…[Zone]` → a zoned view), ISO 8601 basic/extended dates and date-times, epoch millis, or a {@link DateTime}. Years 0000–9999. Throws on bad input. */
  parse(input: DateTimeInput): DateTime;
  /** Builds an instant from calendar {@link DateTimeParts}, interpreted in `zone` (else UTC). */
  from(parts: DateTimeParts, zone?: string): DateTime;
  /** Builds a calendar {@link PlainDate} (no time, no zone) from `YYYY-MM-DD`, `YYYYMMDD`, `{ year, month, day }` or a date. A string with a time or offset throws. */
  date(input: PlainDateInput): PlainDate;
}

/** Date-time factory (immutable UTC instants + zoned views). Always available. */

// ─────────────────────────────────────────────────────────────────────────────
// text — immutable string value-util (Pythonic names, JS semantics). Always on.
// ─────────────────────────────────────────────────────────────────────────────

/** Options for {@link Text.mask} / {@link Text.redact}. */
interface TextMaskOptions {
  /** Number of trailing characters to leave visible (default 4). */
  keep?: number;
  /** Single character to mask with (default `"*"`). */
  char?: string;
}

/** Options for {@link Text.truncate}. */
interface TextTruncateOptions {
  /** Marker appended when truncation happens; counts toward the limit (default `"…"`). */
  ellipsis?: string;
}

/**
 * An immutable string value with a Python-flavored, snake_case surface. Method NAMES rename native
 * JS string operations; SEMANTICS are JavaScript's — counting and width are UTF-16 code units, and
 * casing is Unicode-default (locale-independent, hence deterministic). Content transforms return a
 * new `Text`; `split`/predicates/`count`/`len` return plain values. Unwrap with `.value`; it also
 * coerces to a plain string via `String(...)` and serializes as a plain string in `json()`.
 */
interface Text {
  /** The underlying plain string. */
  readonly value: string;

  // case
  /** Lowercase (Unicode-default). */
  lower(): Text;
  /** Uppercase (Unicode-default). */
  upper(): Text;
  /** Uppercase the first character, lowercase the rest. */
  capitalize(): Text;
  /** Capitalize the first character of each whitespace-separated word. */
  title(): Text;
  /** Swap the case of each ASCII letter. */
  swap_case(): Text;

  // strip (optional set of characters to strip, else whitespace)
  /** Strip `chars` (or whitespace) from both ends. */
  strip(chars?: string): Text;
  /** Strip `chars` (or whitespace) from the left. */
  lstrip(chars?: string): Text;
  /** Strip `chars` (or whitespace) from the right. */
  rstrip(chars?: string): Text;

  // prefix / suffix
  /** Whether the string starts with `prefix`. */
  starts_with(prefix: string | Text): boolean;
  /** Whether the string ends with `suffix`. */
  ends_with(suffix: string | Text): boolean;
  /** Remove `prefix` if present (else unchanged). */
  removeprefix(prefix: string | Text): Text;
  /** Remove `suffix` if present (else unchanged). */
  removesuffix(suffix: string | Text): Text;

  /** Replace ALL occurrences of `old` with `neu` (Python `str.replace` semantics). */
  replace(old: string | Text, neu: string | Text): Text;
  /** Count non-overlapping occurrences of `sub` (an empty needle yields `len + 1`). */
  count(sub: string | Text): number;

  // splitting (returns plain strings)
  /** Split on `sep`; optional `maxsplit` keeps the remainder in the final piece. */
  split(sep: string | Text, maxsplit?: number): string[];
  /** Split on `sep` from the right; optional `maxsplit` keeps the remainder in the first piece. */
  rsplit(sep: string | Text, maxsplit?: number): string[];
  /** Split into lines on `\n` / `\r` / `\r\n`. */
  splitlines(): string[];

  // padding / alignment (width is bounded; an oversize width throws)
  /** Left-pad with `"0"` to `width`, honoring a leading sign. */
  zfill(width: number): Text;
  /** Left-justify to `width`, padding on the right with `fill` (default space). */
  ljust(width: number, fill?: string): Text;
  /** Right-justify to `width`, padding on the left with `fill` (default space). */
  rjust(width: number, fill?: string): Text;
  /** Center within `width`, padding both sides with `fill` (default space). */
  center(width: number, fill?: string): Text;

  // character-class predicates (false for the empty string)
  /** Whether every character is a Unicode decimal digit. */
  is_digit(): boolean;
  /** Whether every character is a Unicode letter. */
  is_alpha(): boolean;
  /** Whether every character is a Unicode letter or decimal digit. */
  is_alnum(): boolean;
  /** Whether every character is whitespace. */
  is_space(): boolean;

  // ERP shaping verbs
  /** Fold diacritics and slugify to a lowercase `a-z0-9` kebab string (non-latin scripts dropped). */
  slugify(): Text;
  /** Mask all but a kept tail — lossy display, not reversible encoding. */
  mask(opts?: TextMaskOptions): Text;
  /** Alias of {@link Text.mask}. */
  redact(opts?: TextMaskOptions): Text;
  /** Trim and collapse internal whitespace runs to single spaces. */
  collapse(): Text;
  /** Shorten to at most `limit` code units, appending the ellipsis marker when truncated. */
  truncate(limit: number, opts?: TextTruncateOptions): Text;

  // length + interop
  /** Length in UTF-16 code units. */
  len(): number;
  /** The underlying plain string. */
  to_string(): string;
  toString(): string;
  valueOf(): string;
  toJSON(): string;
}

/** String value-util factory. `$std.text(input)` wraps any value as an immutable string. Always available. */
interface TextFactory {
  (input: unknown): Text;
}

/** Immutable string value-util (Pythonic names, JS semantics). Always available. */

// ─────────────────────────────────────────────────────────────────────────────
// `template` — Jinja2 string templating (always available, both profiles)
// Deterministic: no clock/random builtins; rendering is a pure function of (source, context).
// ─────────────────────────────────────────────────────────────────────────────

/**
 * A compiled template. Re-usable across contexts; render it with a plain object of merge-tag
 * values. Undefined merge tags render empty by default — set a placeholder with {@link missing}.
 *
 * @example
 * $std.template.html("<p>Hi {{ name }}</p>").render({ name: "Ada" });   // "<p>Hi Ada</p>"
 */
interface CompiledTemplate {
  /** Render the template against a context object, returning the produced string. */
  render(context: Record<string, unknown>): string;
  /** A new template whose undefined merge tags render as `placeholder` (e.g. `"—"`). Immutable. */
  missing(placeholder: string): CompiledTemplate;
  /** The top-level merge tags this template references (sorted) — "what data does it need?". */
  fields(): string[];
}

/**
 * Jinja2 string templating (`{{ expr }}` / `{% stmt %}`). Two explicit escaping modes, no ambiguous
 * default: {@link html} auto-escapes interpolated values (invoices, HTML email); {@link text} emits
 * them verbatim (plain email, SMS, receipts). Deterministic — available under both profiles.
 */
interface TemplateFactory {
  /** Compile with HTML auto-escaping ON. For anything shown in a browser or HTML email. */
  html(source: string): CompiledTemplate;
  /** Compile with NO escaping. For plain email, SMS, receipts. */
  text(source: string): CompiledTemplate;
}

/**
 * A wrapped value ready for checksum verification. Each method asserts only that the value's check
 * digit is INTERNALLY CONSISTENT — never that the entity is real, registered, or active (a
 * checksum-valid card or IBAN can still map to no account). Malformed input (wrong length, stray
 * characters, empty) returns `false`, never throws.
 */
interface Check {
  /** Luhn mod-10 check (ISO/IEC 7812-1) — credit/debit cards, IMEI. Tolerates space/hyphen formatting. */
  luhn(): boolean;
  /** GS1 mod-10 GTIN check digit (ISO/IEC 15420) — UPC-A, EAN-13, GTIN-8, GTIN-14 (strict digits). */
  gtin(): boolean;
  /**
   * ISO/IEC 7064 check-character verification. v1 supports the `"mod_97_10"` system (the check
   * underlying IBAN and LEI): pass the string as-is for a numeric/LEI value; for an IBAN, move its
   * country + check characters to the end first — this method does no rearrangement, registry, or
   * length logic. Unknown `system` → `false`.
   */
  iso7064(system: "mod_97_10"): boolean;
}

/**
 * Checksum verification for cards, barcodes, and standard identifiers. `$std.check(value)` wraps a
 * value; pick a scheme method (see {@link Check}). Standards-only and registry-free (ISO/IEC
 * 7812-1, 15420, 7064) — deterministic, available under both profiles. It verifies a CONSISTENT
 * check digit, not existence. Registry/jurisdiction validators (`iban`/`bic`/`vat`) and
 * publishing schemes (`isbn`/`issn`) are deliberate non-goals; use `iso7064("mod_97_10")` on a
 * caller-rearranged IBAN for its checksum.
 *
 * @example
 * $std.check("4111111111111111").luhn();                         // true
 * $std.check("4006381333931").gtin();                            // true (EAN-13)
 * $std.check("WEST12345698765432GB82").iso7064("mod_97_10");     // true (rearranged GB82 IBAN)
 */
interface CheckFactory {
  (value: string | number): Check;
}

// ─────────────────────────────────────────────────────────────────────────────
// `list` — a table of records · `dict` — one record (always available)
// Field-name-first, callback-free collection shaping (SQL / Shopify-Liquid names).
// ─────────────────────────────────────────────────────────────────────────────

/**
 * Immutable collection value-util over an array of records. Every verb takes a field-name string or
 * a match-by-example object — never a callback. Transforms return a new `List` (or `Dict`);
 * `sum`/`avg`/`min`/`max` return an exact {@link Decimal} so a currency column is never float-summed.
 * Unwrap with `.to_array()`; it also serializes as a plain array via `toJSON`. Index with `.get(i)`/
 * `.at(i)` (not `[i]`); iterate with `for..of` / spread.
 *
 * @example
 * $std.list(orders).where({ status: "paid" }).sort_by("date").sum("total");   // exact Decimal
 */
interface List {
  // filtering / ordering / selection (no callbacks)
  /** Keep records where every `field: value` in `match` strictly equals the record's field. */
  where(match: Record<string, unknown>): List;
  /** Stable sort by a named field (ascending; `"desc"` for descending). No field → sort elements. */
  sort_by(field?: string, direction?: "asc" | "desc"): List;
  /** A new list of one field's value from each record. */
  column(field: string): List;
  /** Distinct scalars by canonical value — equal money/decimal/datetime/text collapse (money keeps currency distinct). */
  unique(): List;
  /** Distinct records by a named field's canonical value (first occurrence wins). */
  unique_by(field: string): List;
  /** Group records into a {@link Dict} of lists, keyed by the field's canonical value (money keeps its currency). */
  group_by(field: string): Dict;

  // exact aggregates over a named column (blanks/non-numeric skipped)
  /** Exact sum of a column → a {@link Money} (currency-preserving) for a money column, else a {@link Decimal} (empty → `$std.decimal(0)`). Mixed currencies throw. */
  sum(field?: string): Decimal | Money;
  /** Exact average of a column → {@link Money} for a money column, else {@link Decimal}; `null` when empty. Mixed currencies throw. */
  avg(field?: string): Decimal | Money | null;
  /** Minimum of a column → {@link Money} for a money column, else {@link Decimal}; `null` when empty. Mixed currencies throw. */
  min(field?: string): Decimal | Money | null;
  /** Maximum of a column → {@link Money} for a money column, else {@link Decimal}; `null` when empty. Mixed currencies throw. */
  max(field?: string): Decimal | Money | null;
  /** Number of elements (a plain count, never money). */
  count(): number;

  // access + interop
  /** Element at `i` (negative counts from the end); `undefined` if out of range. */
  get(i: number): unknown;
  /** Alias of {@link List.get}. */
  at(i: number): unknown;
  /** First element, or `null` when empty. */
  first(): unknown;
  /** Last element, or `null` when empty. */
  last(): unknown;
  /** Number of elements. */
  len(): number;
  /** The underlying plain array (a defensive copy). */
  to_array(): unknown[];
  toJSON(): unknown[];
  toString(): string;
  valueOf(): unknown[];
  [Symbol.iterator](): Iterator<unknown>;
}

/** Collection value-util factory. `$std.list(input)` wraps an array (non-array → single/empty). Always available. */
interface ListFactory {
  (input?: unknown): List;
}

/** Immutable table-of-records value-util (field-name-first, callback-free). Always available. */

/**
 * Immutable record value-util over one plain object (string keys). Safe nested reads and key/value
 * reshaping, no callbacks. Transforms return a new `Dict` (or {@link List}); unwrap with
 * `.to_object()`; it also serializes as a plain object via `toJSON`.
 *
 * @example
 * $std.dict(customer).get("address.city", "—");   // safe nested read with a default
 */
interface Dict {
  /** Read a dotted path (`"a.b.c"`), returning the value or `def` (else `undefined`) on any miss. */
  get(path: string, def?: unknown): unknown;
  /** A new dict with only the named keys that are present. */
  pick(...fields: string[]): Dict;
  /** A new dict without the named keys. */
  omit(...fields: string[]): Dict;
  /** Own-key membership. */
  has(field: string): boolean;
  /** A new dict: shallow last-wins merge of the receiver with `other`. */
  merge(other: Record<string, unknown> | Dict): Dict;
  /** Own string keys, in insertion order, as a {@link List}. */
  keys(): List;
  /** Own values, in insertion order, as a {@link List}. */
  values(): List;
  /** Own `[key, value]` pairs, in insertion order, as a {@link List}. */
  entries(): List;
  /** The underlying plain object (a defensive copy). */
  to_object(): Record<string, unknown>;
  toJSON(): Record<string, unknown>;
  toString(): string;
  valueOf(): Record<string, unknown>;
}

/** Record value-util factory. `$std.dict(input)` wraps a plain object (non-object → empty). Always available. */
interface DictFactory {
  (input?: unknown): Dict;
}

/** Immutable one-record value-util (field-name-first, callback-free). Always available. */

// ─────────────────────────────────────────────────────────────────────────────
// Response `meta` — per-capability op metrics keyed by name (`meta.io.<name>`)
// ─────────────────────────────────────────────────────────────────────────────

/** One capability operation's metric. Shape varies by capability; a fragment may narrow it. */
type IoMetric = Record<string, unknown>;

/**
 * The `meta` object the server attaches to every response. `io` carries one entry per capability
 * the request actually used, keyed by name (`meta.io.http`, `meta.io.<resource-name>`, …), each an
 * array of that capability's per-operation metrics. Empty capabilities are omitted.
 */
interface ResponseMeta {
  /** Correlation id — also logged server-side with the raw cause. */
  trace_id: string;
  /** Registered-script key, echoed back in key mode. */
  key?: string;
  /** Partition key, echoed back when supplied. */
  partition?: string;
  /** Script size in bytes. */
  script_bytes: number;
  /** Context payload size in bytes. */
  context_bytes: number;
  /** Total input size in bytes (script + context). */
  total_input_bytes: number;
  /** Execution time in microseconds. */
  exec_time_us: number;
  /** Per-capability operation metrics, keyed by capability name. */
  io: Record<string, IoMetric[]>;
}
// ─────────────────────────────────────────────────────────────────────────────
// `$std.crypto` / `$std.env` / `$std.secrets` — runtime stdlib (crypto always on)
// ─────────────────────────────────────────────────────────────────────────────

/** HMAC hash algorithm. */
type SysHmacAlgo = "sha256" | "sha512";

/** Output encoding for an HMAC digest. */
type SysEncoding = "hex" | "base64" | "base64url";

/** A reversible encode/decode pair (UTF-8 string ⇄ encoded string). */
interface SysCodec {
  /** Encodes a UTF-8 string. */
  encode(input: string): string;
  /** Decodes back to a UTF-8 string (throws on invalid input). */
  decode(input: string): string;
}

/**
 * Pure crypto + encoding helpers (always available). Hashing/HMAC are one-way;
 * the codecs are reversible. A {@link SysSecret} handle may be passed **only** as the
 * `key` of {@link hmac} — every other helper takes a plain `string` and so rejects it.
 */
interface SysCrypto {
  /** SHA-256 of `data`, hex-encoded. */
  sha256(data: string): string;
  /** SHA-512 of `data`, hex-encoded. */
  sha512(data: string): string;
  /**
   * HMAC of `msg` under `key`, `encoding`-encoded (default `"hex"`). `key` may be a
   * {@link SysSecret} handle — it is resolved server-side; the plaintext never enters JS.
   * @example $std.crypto.hmac("sha256", $std.secrets.SIGNING_KEY, body);
   */
  hmac(
    algo: SysHmacAlgo,
    key: string | SysSecret,
    msg: string,
    encoding?: SysEncoding,
  ): string;
  /** A time-ordered v7 UUID (millisecond timestamp prefix + random tail). */
  uuid(): string;
  /** Standard base64 codec. */
  base64: SysCodec;
  /** URL-safe base64 (no padding) codec. */
  base64url: SysCodec;
  /** Hex codec. */
  hex: SysCodec;
  /** Percent-encoding (URL escape) codec. */
  url: SysCodec;
}

/**
 * An opaque secret handle from {@link Sys.secrets}. The plaintext **never enters JS** —
 * pass it as the `key` of {@link SysCrypto.hmac}; any coercion (`String(x)`, a template
 * literal, `JSON.stringify`) yields `"[secret:NAME]"`, never the value.
 */
interface SysSecret {
  /** Yields `"[secret:NAME]"` — never the plaintext. */
  toString(): string;
  /** Yields `"[secret:NAME]"` — never the plaintext. */
  toJSON(): string;
}

/**
 * Plain, returnable operator config values from `config.sys.env`, at `$std.env`. Typed as
 * possibly `undefined` so you can probe optional keys (`$std.env.FLAG === undefined`); a key you
 * know is set can be used directly.
 */
type SysEnv = { readonly [key: string]: string | undefined };

/**
 * Opaque secret handles from `config.sys.secrets` (see {@link SysSecret}), at `$std.secrets`. Typed
 * as always-present (you reference the keys you provisioned) so a handle drops straight into
 * {@link SysCrypto.hmac} without a null check; an unprovisioned key is `undefined` at runtime.
 */
type SysSecrets = { readonly [key: string]: SysSecret };

// ─────────────────────────────────────────────────────────────────────────────
// `$std.io` — the channel composed capabilities ride (present only when one is enabled)
// ─────────────────────────────────────────────────────────────────────────────

/**
 * The in-process channel a composed capability (a `CapabilityDef` an embedder compiled into their
 * own binary) routes through: `name` is the capability, served by the backend registered under it.
 * Present only when the embedder enables at least one composed capability — the stock server
 * enables none, so there it is `undefined`.
 */
interface Io {
  /**
   * Invokes `action` on the resource `name` with an (optional) JSON `payload`, returning the
   * backend's JSON response. A name that is not registered and enabled throws `RESOURCE_NOT_FOUND`.
   * @example $std.io.call("kv", "get", { key: "name" });
   */
  call(name: string, action: string, payload?: unknown): any;
  /** Binds `name` once, returning a caller `(action, payload?) => any` for that resource. */
  channel(name: string): (action: string, payload?: unknown) => any;
}

// ─────────────────────────────────────────────────────────────────────────────
// `$std` — the canonical namespace of every built-in (globals are a projection)
// ─────────────────────────────────────────────────────────────────────────────

/**
 * The single namespace object holding **every** built-in the sandbox provides. Each member is
 * defined once here; the bare globals `$`, `json`, `log`, and `emit` are a thin projection of the
 * curated subset (identity-equal references). `$std` is deep-frozen before your `handler` runs.
 *
 * Value-utils and `crypto` are always available; `env`/`secrets` populate only with `config.sys`;
 * `io`/`http` exist only when enabled (guard with `typeof` if optional). Under the
 * deterministic profile `$std.datetime.now` and `$std.crypto.uuid` are removed.
 */
interface Std {
  /** Currency-safe money — also the `$` global. See {@link MoneyFactory}. */
  money: MoneyFactory;
  /** Exact, arbitrary-precision non-money numbers. See {@link DecimalFactory}. */
  decimal: DecimalFactory;
  /** Immutable, Python-flavored string value-util. See {@link TextFactory}. */
  text: TextFactory;
  /** Immutable UTC-instant date/time value-util. See {@link DateTimeFactory}. */
  datetime: DateTimeFactory;
  /** Field-name-first immutable list value-util. See {@link ListFactory}. */
  list: ListFactory;
  /** Field-name-first immutable record value-util. See {@link DictFactory}. */
  dict: DictFactory;
  /** Deterministic Jinja2 string templating (html/text modes). See {@link TemplateFactory}. */
  template: TemplateFactory;
  /** Checksum verification (Luhn/GTIN/ISO-7064) — consistent check digit, not existence. See {@link CheckFactory}. */
  check: CheckFactory;
  /** The channel composed capabilities route through. Present only when one is enabled. See {@link Io}. */
  io: Io;
  /** SSRF-guarded HTTP client. Present only when `config.allowed_hosts` is set. See {@link HttpClient}. */
  http: HttpClient;
  /** Pure crypto + encoding helpers (always available). See {@link SysCrypto}. */
  crypto: SysCrypto;
  /** Plain operator config values from `config.sys.env`. See {@link SysEnv}. */
  env: SysEnv;
  /** Opaque secret handles from `config.sys.secrets`. See {@link SysSecrets}. */
  secrets: SysSecrets;
  /** Builds the `{ data, error }` response envelope — also the `json` global. See {@link JsonFn}. */
  json: JsonFn;
  /** Structured, leveled diagnostic logger — also the `log` global. See {@link Logger}. */
  log: Logger;
  /** Proposes a tagged effect — also the `emit` global. See {@link EmitFn}. */
  emit: EmitFn;
}

/** The canonical namespace of every built-in. Globals below are a projection of it. */
declare const $std: Std;

// The curated bare globals — each DERIVED from {@link Std} (indexed-access types) so they can never
// drift from the namespace, and each the same object reference as its `$std` member at runtime.

/** Currency-safe money construction. The same object as {@link Std.money} (`$ === $std.money`). */
declare const $: Std["money"];
/** Builds the `{ data, error }` response envelope. The same object as {@link Std.json}. */
declare const json: Std["json"];
/** The diagnostic logger. The same object as {@link Std.log}. */
declare const log: Std["log"];
/** Proposes a tagged effect. The same object as {@link Std.emit}. */
declare const emit: Std["emit"];

// ─────────────────────────────────────────────────────────────────────────────
// `http` — SSRF-guarded HTTP client (present when `config.allowed_hosts` is set)
// ─────────────────────────────────────────────────────────────────────────────

/** Request/response header map. */
interface HttpHeaders {
  [name: string]: string;
}

/** Query-string parameters for `$std.http.get` (values are stringified). */
interface QueryParams {
  [name: string]: string | number | boolean;
}

/** Result of an `http.*` call. */
interface ApiResponse<T = any> {
  /** HTTP status code, or `0` if the request failed before a response (transport error). */
  status: number;
  /** Parsed JSON body (raw string if not JSON). Present on any HTTP response; absent on a transport failure. */
  data?: T;
  /**
   * In-band transport error — present only when `status === 0` (the request never reached
   * a response). `http` never throws (§13): inspect this inline instead of `try/catch`.
   */
  error?: ApiTransportError;
}

/** Structured transport error on an `http.*` call (`status: 0`). */
interface ApiTransportError {
  /** Stable code: `HTTP_TIMEOUT` | `HTTP_CONNECT` | `HTTP_SSRF_BLOCKED` | `HTTP_BODY_TOO_LARGE` | `HTTP_OP_LIMIT` | `HTTP_ERROR`. */
  code: string;
  /** `true` ⇒ a retry may succeed (transient). */
  retryable: boolean;
  /** Who should act: `"operator"` (network/upstream) or `"developer"` (e.g. blocked host). */
  owner: string;
  /** Always `"api"`. */
  source: string;
  /** Human-safe cause. */
  message?: string;
}

/**
 * HTTP client whose targets are **script-controlled**, so it is SSRF-guarded:
 * only `http`/`https`, the host must be in `config.allowed_hosts`, and
 * private/internal IPs are blocked (re-validated across redirects).
 */
interface HttpClient {
  /**
   * `GET url`, with optional query params appended.
   * @example $std.http.get("https://api.example.com/items", { page: 2 });
   */
  get<T = any>(
    url: string,
    params?: QueryParams,
    headers?: HttpHeaders,
  ): ApiResponse<T>;
  /** `POST url` with a JSON `body`. */
  post<T = any>(
    url: string,
    body?: unknown,
    headers?: HttpHeaders,
  ): ApiResponse<T>;
  /** `PUT url` with a JSON `body`. */
  put<T = any>(
    url: string,
    body?: unknown,
    headers?: HttpHeaders,
  ): ApiResponse<T>;
  /** `PATCH url` with a JSON `body`. */
  patch<T = any>(
    url: string,
    body?: unknown,
    headers?: HttpHeaders,
  ): ApiResponse<T>;
  /** `DELETE url`. */
  delete<T = any>(url: string, headers?: HttpHeaders): ApiResponse<T>;
}

// The HTTP client is reached as `$std.http` (see the {@link Std} namespace); it has no bare global.
// Present only when `config.allowed_hosts` is non-empty — guard with `typeof $std.http`.
