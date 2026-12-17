//! Human-readable `runlet test` report: one line per case, mismatch details, a summary line.

use std::io::{self, Write};

use serde_json::Value;

use super::assert::Mismatch;
use super::runner::{CaseResult, CaseStatus};

/// Writes `json` indented by `indent` spaces, one line at a time.
fn write_pretty(out: &mut dyn Write, json: &Value, indent: &str) -> io::Result<()> {
    let pretty = serde_json::to_string_pretty(json).map_err(io::Error::other)?;
    for line in pretty.lines() {
        writeln!(out, "{indent}{line}")?;
    }
    Ok(())
}

/// Writes one mismatch: `  <field>: expected <json> got <json>`, plus its note if any.
fn write_mismatch(out: &mut dyn Write, mismatch: &Mismatch) -> io::Result<()> {
    writeln!(
        out,
        "  {}: expected {} got {}",
        mismatch.field, mismatch.expected, mismatch.actual
    )?;
    if let Some(note) = &mismatch.note {
        writeln!(out, "    ({note})")?;
    }
    Ok(())
}

/// Renders the results: `PASS` / `FAIL` / `SKIP key › name` lines (failures followed by their
/// mismatches; with `verbose`, every executed case followed by its pretty envelope), then
/// `N passed, M failed, K skipped`.
///
/// # Errors
///
/// Returns any error writing to `out`.
pub(crate) fn render(results: &[CaseResult], verbose: bool, out: &mut dyn Write) -> io::Result<()> {
    let (mut passed, mut failed, mut skipped) = (0_usize, 0_usize, 0_usize);
    for result in results {
        let label = format!("{} › {}", result.key, result.name);
        match &result.status {
            CaseStatus::Pass => {
                passed = passed.saturating_add(1);
                writeln!(out, "PASS {label}")?;
            }
            CaseStatus::Fail(mismatches) => {
                failed = failed.saturating_add(1);
                writeln!(out, "FAIL {label}")?;
                for mismatch in mismatches {
                    write_mismatch(out, mismatch)?;
                }
            }
            CaseStatus::Skipped => {
                skipped = skipped.saturating_add(1);
                writeln!(out, "SKIP {label} (live)")?;
            }
        }
        if verbose && !matches!(result.status, CaseStatus::Skipped) {
            write_pretty(out, &result.envelope, "    ")?;
        }
    }
    writeln!(out, "{passed} passed, {failed} failed, {skipped} skipped")
}
