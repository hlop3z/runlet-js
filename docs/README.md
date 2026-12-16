# jsbox — Friendly Guide 📦

Welcome! This is the easy guide to using **jsbox**. No scary words. Promise.

## What is jsbox? (the 10-second version)

Imagine a little **robot in a box** 🤖. You hand the robot:

1. a **note** that says what to do (a small JavaScript function), and
2. some **stuff to work with** (your data).

The robot does the work _inside the box_ (so it can never make a mess on your
computer), and hands you back an **answer**. That's it!

You talk to the robot by sending a message to `POST /execute`. One message, one job, one
answer — an ordered multi-step flow belongs in **one script**.

## Start here 👇

Read these in order. Each one is short.

1. **[Getting Started](01-getting-started.md)** — your very first script, and the
   shape of every answer.
2. **[`http` — talk to the internet](02-api.md)** — fetch data from other websites.
3. **[Reach a database or your own service](03-capabilities.md)** — reach a database, cache,
   queue, mail relay, or any service: `http` to a local service, or build your own capability. 🔌
4. **[`$` — Money & Exact Numbers](05-decimal.md)** — currency-safe money with `$("19.99",
   "USD")` (tax, penny-safe splits) plus `Decimal` for exact non-money math. Always on. 💵
5. **[`$std` — the built-in toolbox](09-sys.md)** — hashing, signing, and
   use-but-never-see secrets. Always on (no setup) for `crypto`. 🧰
6. **[`datetime` — dates & times done right](10-datetime.md)** — parse, calendar math,
   period boundaries, and **timezone-correct** answers. Always on. 📅
7. **[Hasura — GraphQL the easy way](11-hasura.md)** — the `hasura/client` module:
   query Hasura with one line and never miss a hidden GraphQL error. 🚀
8. **[`text` — tidy strings the easy way](12-text.md)** — clean, pad, slug, and mask
   strings with Python-style names (`lower`, `strip`, `zfill`, `slugify`). Always on. ✂️
9. **[`list` & `dict` — tidy tables and records](13-lists-and-dicts.md)** — filter, sort,
   group, and sum by field name, no functions needed (`where`, `sort_by`, `group_by`, `sum`,
   `get`). Always on. 📋
10. **[`template` — fill-in-the-blank text](14-template.md)** — turn data into invoices, emails,
   SMS, and receipts with `{{ blanks }}`; `html` mode auto-escapes, `text` mode is verbatim.
   Always on. 📝
11. **[`check` — is this number typed right?](15-check.md)** — catch typos in cards, barcodes,
   and bank codes with their built-in check digit (`luhn`, `gtin`, `iso7064`). Always on. ✅
12. **[When Things Go Wrong (Errors)](99-errors.md)** — what the robot hands back when
   something fails, and how to read it. 🚦

## The super-powers 🦸

Your robot starts with **no** super-powers. You turn each one on by adding a
little `config` to your message. That keeps things safe.

There is **one** built-in super-power:

| Super-power | What it does                          | Turn it on with          |
| ----------- | ------------------------------------- | ------------------------ |
| `http`      | Talk to other websites                | `config.allowed_hosts`   |

Anything else — a database, a cache, a queue, a mail relay, object storage — lives in a small helper service the
grown-up (operator) runs next to the robot. That helper holds the keys and passwords; your script
just calls it with `http` (allowlist it as `"localhost:8000"`). The passwords never enter your
request or the robot's box. See **[Reach a database or your own service](03-capabilities.md)**.

(`$` / `$std.money` — currency-safe money — `$std.decimal` — exact numbers — `$std.datetime` — dates &
times — and **`$std.crypto`** are the exceptions: they're **always on**, no config. Only
`$std.env` / `$std.secrets` need `config.sys`.)

If you don't turn a super-power on, the robot simply doesn't have it. (For example, with no
`allowed_hosts`, `http` is `undefined` — it isn't there at all.)

## Going further 🛠️

For builders and operators (a bit more advanced):

- **[Authoring modules](modules.md)** — write reusable `import`able helper libraries
  (with npm/esbuild) that your handlers can share.
- **[Deployment & hardening](deployment.md)** — the production checklist: what to set
  before you point real traffic at it, and why.
- **Behavioral contract (specs)** — the testable "what the system guarantees" lives in
  [`openspec/specs/`](../openspec/specs/) (capabilities, execution, resilience, registries,
  observability). Browse with `openspec list --specs` / `openspec show <name>`.
- **Design notes (rationale)** — the architecture deep-dives, the "why": [resilience](design/resilience.md)
  (timeouts, bulkheads, fairness), [composable core](design/composable-core.md)
  (the one built-in and composing your own capability),
  [script registry](design/script-registry.md), and
  [injectable modules](design/injectable-modules.md).
