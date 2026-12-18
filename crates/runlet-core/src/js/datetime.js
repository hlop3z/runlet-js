(function () {
  // The first-class `datetime` value-util (beside `$`/`money`/`Decimal`). An immutable value is a
  // canonical UTC instant (`ms`, epoch milliseconds) plus an optional IANA `zone` for a *view*: the
  // zone changes only how components/boundaries/formatting resolve, never the underlying instant.
  // All calendar/timezone math is served by the Rust `datetime` domain over the shared `__sys`
  // bridge — this file is the thin, immutable, snake_case wrapper.
  function call(op, payload) {
    var raw = __sys("datetime", op, JSON.stringify(payload || {}));
    var res = JSON.parse(raw);
    if (res && res.error) throw new Error(res.error);
    return res.v;
  }

  // ms = canonical UTC epoch millis; zone = IANA name of a view (undefined ⇒ UTC interpretation).
  function DateTime(ms, zone) {
    this.ms = ms;
    this.zone = zone;
  }

  function isDateTime(x) { return x instanceof DateTime; }

  // Base FFI payload for a value: the instant, plus its view zone when this is a zoned view.
  function payloadFor(self, extra) {
    var p = extra || {};
    p.ms = self.ms;
    if (self.zone !== undefined) p.zone = self.zone;
    return p;
  }

  // The component bundle, computed once per value (in its view zone) and memoized.
  function partsOf(self) {
    if (self._parts === undefined) {
      Object.defineProperty(self, "_parts", { value: call("parts", payloadFor(self)) });
    }
    return self._parts;
  }

  // A date is a calendar day, a datetime an instant: mixing them throws, in both directions.
  var MIXED = "cannot mix a date and a datetime";

  // Epoch millis of another operand: a datetime value, an integer epoch-millis number, or a date
  // string (parsed, never coerced). Anything else throws rather than silently becoming NaN.
  // `method` is the calling method's name; every error starts with it.
  function msOf(other, method) {
    if (isDateTime(other)) return other.ms;
    if (typeof other === "number" && Number.isInteger(other)) return other;
    if (typeof other === "string") {
      try { return parse(other).ms; } catch (e) {
        var text = String(e.message);
        throw new Error(text.indexOf(method + ":") === 0 ? text : method + ": " + text);
      }
    }
    if (other instanceof PlainDate) throw new Error(method + ": " + MIXED);
    throw new Error(method + ": expected a datetime, epoch ms or date string");
  }

  // Delta keys a shift accepts; anything else (a typo such as `day`) throws instead of being
  // silently ignored.
  var DATETIME_UNITS = ["years", "months", "weeks", "days", "hours", "minutes", "seconds", "ms"];
  function checkUnits(delta, allowed, method) {
    var keys = Object.keys(delta || {});
    for (var i = 0; i < keys.length; i++) {
      if (allowed.indexOf(keys[i]) < 0) throw new Error(method + ": unknown unit '" + keys[i] + "'");
    }
  }
  // A delta is a plain object of units (or, handled earlier, a duration string); anything else
  // (a number, boolean, null, array, Date, Map, a date/datetime value, or nothing) throws instead
  // of silently shifting by zero.
  function checkDelta(delta, method) {
    var proto = delta !== null && typeof delta === "object" ? Object.getPrototypeOf(delta) : 0;
    if (proto !== Object.prototype && proto !== null) {
      throw new Error(method + ": delta must be a plain object or ISO 8601 duration string");
    }
  }
  // Calendar units (years, months, weeks, days) are whole: each present value must be a safe
  // integer — never coerced ('1' + 2), truncated (1.5) or dropped (NaN, null). Shared by both types.
  var CALENDAR_UNITS = ["years", "months", "weeks", "days"];
  function checkCalendarUnits(delta, method) {
    for (var i = 0; i < CALENDAR_UNITS.length; i++) {
      var v = delta[CALENDAR_UNITS[i]];
      if (v !== undefined && !Number.isSafeInteger(v)) {
        throw new Error(method + ": " + CALENDAR_UNITS[i] + " must be an integer");
      }
    }
  }
  // A summed delta component must itself stay a safe integer before it crosses the bridge.
  function checkSum(n, method) {
    if (!Number.isSafeInteger(n)) throw new Error(method + ": duration out of range");
    return n;
  }
  function checkPattern(pattern) {
    if (typeof pattern !== "string") throw new Error("format: pattern must be a string");
  }

  // ---- calendar arithmetic ----------------------------------------------
  // Calendar units move the date on the view's local calendar, keeping wall-clock time (years fold
  // into months, weeks into days); clock units are exact elapsed time added afterwards. The Rust
  // side clamps end-of-month (Jan 31 + 1mo → Feb 28/29) and resolves DST gaps/folds.
  function monthsOf(delta) {
    var x = delta || {};
    return (x.years || 0) * 12 + (x.months || 0);
  }
  function daysOf(delta) {
    var x = delta || {};
    return (x.weeks || 0) * 7 + (x.days || 0);
  }
  // Clock units summed to exact milliseconds. Each present value must be a finite number
  // (fractions allowed: 1.5 hours is 90 minutes) that is a whole number of milliseconds — a
  // sub-ms remainder throws rather than being rounded away.
  var CLOCK_MS = [["hours", 3600000], ["minutes", 60000], ["seconds", 1000], ["ms", 1]];
  function fixedMs(delta, method) {
    var total = 0;
    for (var i = 0; i < CLOCK_MS.length; i++) {
      var v = delta[CLOCK_MS[i][0]];
      if (v === undefined) continue;
      if (typeof v !== "number" || !isFinite(v)) {
        throw new Error(method + ": " + CLOCK_MS[i][0] + " must be a number");
      }
      // `v * m` carries float noise (1.1 h → 3960000.0000000005 ms); round, then dividing back to
      // exactly `v` proves `v` is a whole number of ms ({ms: 0.5} → 0 / 1 !== 0.5 throws).
      var m = CLOCK_MS[i][1];
      var r = Math.round(v * m);
      if (!isFinite(r)) throw new Error(method + ": duration out of range");
      if (r / m !== v) throw new Error(method + ": duration finer than milliseconds");
      total += r;
    }
    return checkSum(total, method);
  }
  // An ISO 8601 duration string ("P1Y2M3W4DT5H6M7.5S", leading "-") → {months, days, fixed_ms},
  // parsed by the Rust `duration` domain. Errors lead with the calling method's name.
  function durationOf(text, method) {
    var res = JSON.parse(__sys("duration", "parse", JSON.stringify({ text: text })));
    if (res && res.error) throw new Error(method + ": " + res.error);
    return res.v;
  }
  function shifted(self, delta, sign, method) {
    var p;
    if (typeof delta === "string") {
      var dur = durationOf(delta, method);
      p = payloadFor(self, {
        months: sign * dur.months, days: sign * dur.days, fixed_ms: sign * dur.fixed_ms,
      });
    } else {
      checkDelta(delta, method);
      checkUnits(delta, DATETIME_UNITS, method);
      checkCalendarUnits(delta, method);
      p = payloadFor(self, {
        months: sign * checkSum(monthsOf(delta), method),
        days: sign * checkSum(daysOf(delta), method),
        fixed_ms: sign * fixedMs(delta, method),
      });
    }
    try { return new DateTime(call("add", p), self.zone); } catch (e) {
      var text = String(e.message);
      throw new Error(text.indexOf(method + ":") === 0 ? text : method + ": " + text);
    }
  }
  DateTime.prototype.add = function (delta) { return shifted(this, delta, 1, "add"); };
  DateTime.prototype.sub = function (delta) { return shifted(this, delta, -1, "sub"); };

  // ---- difference -------------------------------------------------------
  var UNIT_MS = {
    ms: 1, seconds: 1000, minutes: 60000, hours: 3600000, days: 86400000, weeks: 604800000,
  };
  DateTime.prototype.diff = function (other) {
    return call("diff", { a: this.ms, b: msOf(other, "diff") });
  };
  // A calendar difference `this − other` ({sign, years … ms, iso}) from jiff `until` on the view
  // zone's calendar (UTC without a view), so `other.add(span.iso)` gives back `this`.
  function unitName(unit, method) {
    if (typeof unit !== "string") throw new Error(method + ": unknown unit '" + String(unit) + "'");
    return unit;
  }
  function datetimeSpan(self, other, unit, method) {
    var p = { a: self.ms, b: msOf(other, method), largest: unitName(unit, method) };
    if (self.zone !== undefined) p.zone = self.zone;
    try { return call("diff_span", p); } catch (e) {
      var text = String(e.message);
      throw new Error(text.indexOf(method + ":") === 0 ? text : method + ": " + text);
    }
  }
  DateTime.prototype.diff_span = function (other, largest_unit) {
    return datetimeSpan(this, other, largest_unit === undefined ? "days" : largest_unit, "diff_span");
  };
  // Fixed-length units (days = 24 h) are whole elapsed units truncated toward zero; months and
  // years are the calendar component of `diff_span(other, unit)`.
  DateTime.prototype.diff_in = function (other, unit) {
    if (unit === "months" || unit === "years") return datetimeSpan(this, other, unit, "diff_in")[unit];
    if (typeof unit !== "string" || !Object.prototype.hasOwnProperty.call(UNIT_MS, unit)) {
      throw new Error("diff_in: unknown unit '" + String(unit) + "'");
    }
    var whole = (this.ms - msOf(other, "diff_in")) / UNIT_MS[unit];
    return whole < 0 ? Math.ceil(whole) : Math.floor(whole); // whole units, truncated toward zero
  };

  // ---- components (resolved in the view zone) ---------------------------
  DateTime.prototype.year = function () { return partsOf(this).year; };
  DateTime.prototype.month = function () { return partsOf(this).month; };
  DateTime.prototype.day = function () { return partsOf(this).day; };
  DateTime.prototype.hour = function () { return partsOf(this).hour; };
  DateTime.prototype.minute = function () { return partsOf(this).minute; };
  DateTime.prototype.second = function () { return partsOf(this).second; };
  DateTime.prototype.millisecond = function () { return partsOf(this).millisecond; };
  DateTime.prototype.weekday = function () { return partsOf(this).weekday; }; // ISO 1=Mon…7=Sun
  DateTime.prototype.quarter = function () { return partsOf(this).quarter; };
  DateTime.prototype.day_of_year = function () { return partsOf(this).day_of_year; };
  DateTime.prototype.iso_week = function () { return partsOf(this).iso_week; }; // {week, week_year}
  DateTime.prototype.days_in_month = function () { return partsOf(this).days_in_month; };

  // ---- period boundaries (computed in the view zone) -------------------
  DateTime.prototype.start_of = function (unit) {
    return new DateTime(call("start_of", payloadFor(this, { unit: unit })), this.zone);
  };
  DateTime.prototype.end_of = function (unit) {
    return new DateTime(call("end_of", payloadFor(this, { unit: unit })), this.zone);
  };

  // ---- business days (caller-supplied calendar; the math is in Rust) ----
  // No `is_weekend()`: the weekend is regional (CLDR weekData) and would be volatile data; ask
  // `is_business_day(cal)` with `cal.weekend`, or read `weekday()`.
  // A DateTime takes its calendar date in the view zone, asks the PlainDate methods, and moves by
  // the day delta with one `add({days})`, so the wall-clock time is kept (a DST gap moves forward).
  DateTime.prototype.is_business_day = function (cal) { return this.to_date().is_business_day(cal); };
  DateTime.prototype.add_business_days = function (n, cal) {
    var from = this.to_date();
    var to = from.add_business_days(n, cal);
    if (to === from) return this; // n = 0: the receiver unchanged, even on a weekend
    return this.add({ days: to.diff_in(from, "days") });
  };
  // The receiver maps to its date in its view zone. `other` that already is a calendar date — a
  // PlainDate or a date-only string ("YYYY-MM-DD" / "YYYYMMDD", or an ISO week / ordinal date such
  // as "2026-W29-5" / "2026-191") — is used as that date directly:
  // read as an instant it would be UTC midnight, the day before west of UTC. A datetime, epoch ms
  // or date-time string maps to its date in the receiver's view zone.
  DateTime.prototype.business_days_between = function (other, cal) {
    var method = "business_days_between";
    var otherDate = isPlainDate(other) ? other : undefined;
    if (otherDate === undefined && typeof other === "string") {
      var res = JSON.parse(__sys("date", "parse", JSON.stringify({ input: other })));
      if (res && !res.error) otherDate = new PlainDate(res.v);
    }
    if (otherDate === undefined) {
      var p = { ms: msOf(other, method) };
      if (this.zone !== undefined) p.zone = this.zone;
      otherDate = new PlainDate(callDate(method, "of_instant", p));
    }
    return this.to_date().business_days_between(otherDate, cal);
  };

  // ---- comparison (never reads the ambient clock) ----------------------
  function cmpMs(self, o, method) {
    var a = self.ms, b = msOf(o, method);
    return a < b ? -1 : a > b ? 1 : 0;
  }
  DateTime.prototype.cmp = function (o) { return cmpMs(this, o, "cmp"); };
  DateTime.prototype.eq = function (o) { return cmpMs(this, o, "eq") === 0; };
  DateTime.prototype.lt = function (o) { return cmpMs(this, o, "lt") < 0; };
  DateTime.prototype.lte = function (o) { return cmpMs(this, o, "lte") <= 0; };
  DateTime.prototype.gt = function (o) { return cmpMs(this, o, "gt") > 0; };
  DateTime.prototype.gte = function (o) { return cmpMs(this, o, "gte") >= 0; };
  DateTime.prototype.is_between = function (a, b) {
    return cmpMs(this, a, "is_between") >= 0 && cmpMs(this, b, "is_between") <= 0;
  };

  // ---- timezone view ----------------------------------------------------
  DateTime.prototype.in_zone = function (zone) {
    var z = String(zone);
    call("iso", { ms: this.ms, zone: z }); // validate the zone now (throws on an unknown name)
    return new DateTime(this.ms, z);
  };

  // ---- formatting / read-out -------------------------------------------
  // Resolve the effective render zone: an explicit arg, else this view's zone, else UTC.
  function renderZone(self, zone) {
    return zone !== undefined ? String(zone) : self.zone;
  }
  DateTime.prototype.iso = function (zone) {
    var p = { ms: this.ms };
    var z = renderZone(this, zone);
    if (z !== undefined) p.zone = z;
    return call("iso", p);
  };
  DateTime.prototype.format = function (pattern, zone) {
    checkPattern(pattern);
    var p = { ms: this.ms, pattern: pattern };
    var z = renderZone(this, zone);
    if (z !== undefined) p.zone = z;
    return call("format", p);
  };
  DateTime.prototype.unix = function () { return Math.floor(this.ms / 1000); };
  DateTime.prototype.epoch_ms = function () { return this.ms; };
  // json()/JSON.stringify + coercion serialize losslessly, exactly as iso(): RFC 3339 UTC (`Z`)
  // for a plain value; offset + RFC 9557 `[zone]` suffix for a zoned view, so parse() restores it.
  DateTime.prototype.toJSON = function () { return call("iso", payloadFor(this)); };
  DateTime.prototype.toString = function () { return call("iso", payloadFor(this)); };

  // Internal interop hooks the `list` verbs read (not author-facing, absent from base.d.ts):
  // __order_key → the canonical instant (epoch ms) for chronological ordering; __id_key → the
  // canonical UTC ISO string (never the view zone) for grouping/dedup/equality.
  DateTime.prototype.__order_key = function () { return this.ms; };
  DateTime.prototype.__id_key = function () { return call("iso", { ms: this.ms }); };

  // ---- calendar dates (no time, no zone) --------------------------------
  // A PlainDate is a canonical `YYYY-MM-DD` string `d`. A date is a calendar day, a datetime is an
  // instant: they never mix implicitly — convert with `to_datetime(zone)` / `to_date(zone)`.
  // All date math is served by the Rust `date` domain.
  function callDate(method, op, payload) {
    var res = JSON.parse(__sys("date", op, JSON.stringify(payload)));
    if (res && res.error) {
      var msg = String(res.error);
      // Rust messages say "date: …"; outside the date constructor the caller's method leads.
      if (method !== "date" && msg.indexOf("date:") === 0) msg = method + msg.slice("date".length);
      var own = msg.indexOf(method + ":") === 0 || msg.indexOf("format:") === 0 ||
        msg.indexOf("date:") === 0;
      throw new Error(own ? msg : method + ": " + msg);
    }
    return res.v;
  }

  function PlainDate(d) {
    Object.defineProperty(this, "d", { value: d }); // read-only, like a DateTime's memoized parts
  }

  function isPlainDate(x) { return x instanceof PlainDate; }

  // The canonical `YYYY-MM-DD` of a date operand: a PlainDate or a date string. A DateTime is
  // refused, never truncated.
  function dateOf(x, method) {
    if (isPlainDate(x)) return x.d;
    if (isDateTime(x)) throw new Error(method + ": " + MIXED);
    if (typeof x === "string") return callDate(method, "parse", { input: x });
    throw new Error(method + ": expected a date or date string");
  }

  function dateParts(self) {
    if (self._parts === undefined) {
      Object.defineProperty(self, "_parts", { value: callDate("parts", "parts", { d: self.d }) });
    }
    return self._parts;
  }

  var DATE_CLOCK_KEYS = ["hours", "minutes", "seconds", "ms"];
  function dateShifted(self, delta, sign, method) {
    if (typeof delta === "string") {
      var dur = durationOf(delta, method);
      if (dur.fixed_ms !== 0) throw new Error(method + ": a date has no time units");
      return new PlainDate(callDate(method, "add", {
        d: self.d, months: sign * dur.months, days: sign * dur.days,
      }));
    }
    checkDelta(delta, method);
    var x = delta;
    var i;
    for (i = 0; i < DATE_CLOCK_KEYS.length; i++) {
      if (x[DATE_CLOCK_KEYS[i]] !== undefined) throw new Error(method + ": a date has no time units");
    }
    checkUnits(x, CALENDAR_UNITS, method);
    checkCalendarUnits(x, method);
    return new PlainDate(callDate(method, "add", {
      d: self.d, months: sign * checkSum(monthsOf(x), method),
      days: sign * checkSum(daysOf(x), method),
    }));
  }
  PlainDate.prototype.add = function (delta) { return dateShifted(this, delta, 1, "add"); };
  PlainDate.prototype.sub = function (delta) { return dateShifted(this, delta, -1, "sub"); };

  PlainDate.prototype.year = function () { return dateParts(this).year; };
  PlainDate.prototype.month = function () { return dateParts(this).month; };
  PlainDate.prototype.day = function () { return dateParts(this).day; };
  PlainDate.prototype.weekday = function () { return dateParts(this).weekday; }; // ISO 1=Mon…7=Sun
  PlainDate.prototype.quarter = function () { return dateParts(this).quarter; };
  PlainDate.prototype.day_of_year = function () { return dateParts(this).day_of_year; };
  PlainDate.prototype.iso_week = function () { return dateParts(this).iso_week; };
  PlainDate.prototype.days_in_month = function () { return dateParts(this).days_in_month; };

  PlainDate.prototype.start_of = function (unit) {
    return new PlainDate(callDate("start_of", "start_of", { d: this.d, unit: unit }));
  };
  PlainDate.prototype.end_of = function (unit) {
    return new PlainDate(callDate("end_of", "end_of", { d: this.d, unit: unit }));
  };

  // Canonical strings are zero-padded (years 0000–9999), so string order is chronological order.
  function cmpDate(self, o, method) {
    var a = self.d, b = dateOf(o, method);
    return a < b ? -1 : a > b ? 1 : 0;
  }
  PlainDate.prototype.cmp = function (o) { return cmpDate(this, o, "cmp"); };
  PlainDate.prototype.eq = function (o) { return cmpDate(this, o, "eq") === 0; };
  PlainDate.prototype.lt = function (o) { return cmpDate(this, o, "lt") < 0; };
  PlainDate.prototype.lte = function (o) { return cmpDate(this, o, "lte") <= 0; };
  PlainDate.prototype.gt = function (o) { return cmpDate(this, o, "gt") > 0; };
  PlainDate.prototype.gte = function (o) { return cmpDate(this, o, "gte") >= 0; };
  PlainDate.prototype.is_between = function (a, b) {
    return cmpDate(this, a, "is_between") >= 0 && cmpDate(this, b, "is_between") <= 0;
  };

  // A calendar difference `this − other` in `years|months|weeks|days` (default days) from jiff
  // `Date::until`, so `other.add(span.iso)` gives back `this`. `diff_in` returns one component.
  function dateSpan(self, other, unit, method) {
    return callDate(method, "diff_span", {
      a: self.d, b: dateOf(other, method), largest: unitName(unit, method),
    });
  }
  PlainDate.prototype.diff_span = function (other, largest_unit) {
    return dateSpan(this, other, largest_unit === undefined ? "days" : largest_unit, "diff_span");
  };
  PlainDate.prototype.diff_in = function (other, unit) {
    if (CALENDAR_UNITS.indexOf(unit) < 0) {
      throw new Error("diff_in: unknown unit '" + String(unit) + "'");
    }
    return dateSpan(this, other, unit, "diff_in")[unit];
  };

  // ---- business days on a date (Rust `business` domain) ----------------
  // A calendar is `{weekend?, holidays?}`, validated and applied in Rust (one call per method).
  // MAX_BUSINESS_DAYS / MAX_HOLIDAYS are only O(1) pre-checks mirroring the Rust caps (a test in
  // sys/business.rs ties them); they stop oversize input before it is mapped and serialized.
  var MAX_BUSINESS_DAYS = 100000;
  var MAX_HOLIDAYS = 10000;
  var CALENDAR_KEYS = ["weekend", "holidays"];
  function checkBusinessN(n) {
    if (typeof n !== "number" || !Number.isInteger(n)) {
      throw new Error("add_business_days: n must be an integer");
    }
    if (Math.abs(n) > MAX_BUSINESS_DAYS) {
      throw new Error("add_business_days: |n| exceeds " + MAX_BUSINESS_DAYS);
    }
  }
  // Adds the calendar to `payload`; a PlainDate holiday is sent as its canonical string. A missing
  // (or null) calendar means Sat/Sun and no holidays; an unknown key throws instead of being ignored.
  function withCalendar(payload, cal, method) {
    if (cal === undefined || cal === null) return payload;
    if (typeof cal !== "object" || Array.isArray(cal)) {
      throw new Error(method + ": calendar must be an object");
    }
    var keys = Object.keys(cal);
    for (var i = 0; i < keys.length; i++) {
      if (CALENDAR_KEYS.indexOf(keys[i]) < 0) {
        throw new Error(method + ": unknown calendar key '" + keys[i] + "'");
      }
    }
    if (Array.isArray(cal.weekend) && cal.weekend.length > 7) {
      throw new Error("business calendar: weekend must be distinct ISO weekdays 1-7");
    }
    if (Array.isArray(cal.holidays) && cal.holidays.length > MAX_HOLIDAYS) {
      throw new Error("business calendar: more than " + MAX_HOLIDAYS + " holidays");
    }
    if (cal.weekend !== undefined) payload.weekend = cal.weekend;
    if (cal.holidays !== undefined) {
      payload.holidays = Array.isArray(cal.holidays)
        ? cal.holidays.map(function (h) { return isPlainDate(h) ? h.d : h; })
        : cal.holidays;
    }
    return payload;
  }
  // Rust messages already lead with `add_business_days:` or `business calendar:`; any other
  // message gets the calling method's name in front.
  function callBusiness(method, op, payload) {
    var res = JSON.parse(__sys("business", op, JSON.stringify(payload)));
    if (res && res.error) {
      var msg = String(res.error);
      var own = msg.indexOf(method + ":") === 0 || msg.indexOf("business calendar:") === 0 ||
        msg.indexOf("add_business_days:") === 0;
      throw new Error(own ? msg : method + ": " + msg);
    }
    return res.v;
  }
  PlainDate.prototype.add_business_days = function (n, cal) {
    checkBusinessN(n);
    var method = "add_business_days";
    var d = callBusiness(method, "add", withCalendar({ d: this.d, n: n }, cal, method));
    return d === this.d ? this : new PlainDate(d);
  };
  PlainDate.prototype.is_business_day = function (cal) {
    var method = "is_business_day";
    return callBusiness(method, "is", withCalendar({ d: this.d }, cal, method));
  };
  // Business days in the half-open range [min, max), negative when `other` is before this date.
  PlainDate.prototype.business_days_between = function (other, cal) {
    var method = "business_days_between";
    var b = dateOf(other, method);
    return callBusiness(method, "count", withCalendar({ a: this.d, b: b }, cal, method));
  };

  // Midnight (or `time`, "HH:mm[:ss]") on this date in `zone` (else UTC). A DST gap moves forward;
  // a fold takes the earlier time. The result is a zoned view when a zone is given.
  PlainDate.prototype.to_datetime = function (zone, time) {
    var p = { d: this.d };
    var z = zone === null ? undefined : zone; // null ≡ omitted
    if (z !== undefined) p.zone = z;
    if (time !== undefined) p.time = time;
    return new DateTime(callDate("to_datetime", "to_instant", p), z);
  };

  PlainDate.prototype.iso = function () { return this.d; };
  PlainDate.prototype.format = function (pattern) {
    checkPattern(pattern);
    return callDate("format", "format", { d: this.d, pattern: pattern });
  };
  PlainDate.prototype.toJSON = function () { return this.d; };
  PlainDate.prototype.toString = function () { return this.d; };
  PlainDate.prototype.__order_key = function () { return this.d; };
  PlainDate.prototype.__id_key = function () { return this.d; };

  // The calendar date this instant falls on in `zone` (else this view's zone, else UTC).
  DateTime.prototype.to_date = function (zone) {
    var z = zone !== undefined && zone !== null ? zone : this.zone;
    var p = { ms: this.ms };
    if (z !== undefined) p.zone = z;
    return new PlainDate(callDate("to_date", "of_instant", p));
  };

  function date(input) {
    if (isPlainDate(input)) return input;
    if (isDateTime(input)) throw new Error("date: a datetime is not a date; use to_date(zone)");
    return new PlainDate(callDate("date", "parse", { input: input }));
  }

  // ---- factory ----------------------------------------------------------
  function parse(input) {
    if (isDateTime(input)) return new DateTime(input.ms); // canonicalize: drop any view zone
    // An RFC 9557 `[zone]` suffix comes back as `zone`: the value keeps that view (lossless).
    var parsed = call("parse", { input: input });
    return new DateTime(parsed.ms, parsed.zone === null ? undefined : parsed.zone);
  }
  function from(parts, zone) {
    var p = { parts: parts };
    if (zone !== undefined) p.zone = String(zone);
    return new DateTime(call("from", p));
  }
  // `now` is the sole ambient-clock reader; `js/determinism.js` deletes it under the deterministic
  // profile (removed, not stubbed), leaving parse/from/components/arithmetic intact.
  function now() { return new DateTime(call("now", {})); }

  // datetime(input) ≡ datetime.parse(input); named constructors hang off the same function.
  function make(input) { return parse(input); }
  make.now = now;
  make.parse = parse;
  make.from = from;
  make.date = date;
  $std.datetime = make;
})();
