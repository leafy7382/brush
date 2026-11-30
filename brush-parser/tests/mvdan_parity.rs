//! Differential parity harness comparing `brush-parser` against test corpora
//! exported from `mvdan/sh` (`syntax`).
//!
//! Run with `--nocapture` to print the full quantitative baseline scorecard:
//! ```text
//! cargo test -p brush-parser --test mvdan_parity -- --nocapture
//! ```
//! Set `MVDAN_PARITY_VERBOSE=1` to also list every individual mismatch.

#![cfg(test)]
#![allow(clippy::panic_in_result_fn)]

use std::collections::BTreeMap;
use std::io::Cursor;

use anyhow::Result;
use brush_parser::{ParseError, Parser, ParserOptions};
use serde::Deserialize;

const FILETESTS_JSON: &str = include_str!("fixtures/mvdan/filetests.json");
const ERR_CASES_JSON: &str = include_str!("fixtures/mvdan/err_cases.json");
const PRINT_TESTS_JSON: &str = include_str!("fixtures/mvdan/print_tests.json");
const SIMPLIFY_TESTS_JSON: &str = include_str!("fixtures/mvdan/simplify_tests.json");
const QUOTE_TESTS_JSON: &str = include_str!("fixtures/mvdan/quote_tests.json");
const BRACES_TESTS_JSON: &str = include_str!("fixtures/mvdan/braces_tests.json");

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct FileTestEntry {
    index: usize,
    group: String,
    keep_comments: bool,
    inputs: Vec<String>,
    bash_expect: String,
    #[serde(default)]
    bash_err: String,
    posix_expect: String,
    #[serde(default)]
    posix_err: String,
    #[serde(default)]
    canonical: String,
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct ErrCaseEntry {
    index: usize,
    input: String,
    #[serde(default)]
    input_bytes: Vec<u8>,
    lang: String,
    expected_err: String,
    #[serde(default)]
    bash_expected_err: String,
    #[serde(default)]
    posix_expected_err: String,
    keep_comments: bool,
    bash_should_err: bool,
    posix_should_err: bool,
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct PrintCaseEntry {
    index: usize,
    input: String,
    expected_default: String,
    expected_minify: String,
    expected_single_line: String,
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct PrintTestsFixture {
    canonical_sh: String,
    canonical_sh_expected_default: String,
    canonical_sh_expected_minify: String,
    canonical_sh_expected_single_line: String,
    cases: Vec<PrintCaseEntry>,
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct SimplifyTestEntry {
    index: usize,
    input: String,
    expected: String,
    modified: bool,
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct QuoteTestEntry {
    index: usize,
    input: String,
    #[serde(default)]
    input_bytes: Vec<u8>,
    bash_expected: Option<String>,
    bash_err: bool,
    posix_expected: Option<String>,
    posix_err: bool,
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct BracesTestEntry {
    index: usize,
    input: String,
    split: bool,
    expected_dump: String,
    expected_printed: String,
}

fn parse_bytes(
    bytes: &[u8],
    options: &ParserOptions,
) -> std::result::Result<brush_parser::ast::Program, ParseError> {
    let cursor = Cursor::new(bytes);
    let mut parser = Parser::new(cursor, options);
    parser.parse_program()
}

fn parse_str(
    input: &str,
    options: &ParserOptions,
) -> std::result::Result<brush_parser::ast::Program, ParseError> {
    parse_bytes(input.as_bytes(), options)
}

fn is_verbose() -> bool {
    std::env::var("MVDAN_PARITY_VERBOSE")
        .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn pct(num: usize, den: usize) -> f64 {
    if den == 0 {
        100.0
    } else {
        #[allow(clippy::cast_precision_loss)]
        {
            (num as f64) * 100.0 / (den as f64)
        }
    }
}

fn truncate_debug(s: &str, max_chars: usize) -> String {
    let escaped = format!("{s:?}");
    let mut chars = escaped.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}...")
    } else {
        collected
    }
}

/// Categorize a false-reject (valid input rejected by `brush-parser`) by syntax construct.
fn classify_false_reject(input: &str, err: &ParseError) -> &'static str {
    let trimmed = input.trim();
    if trimmed.contains("coproc") {
        return "coproc";
    }
    if trimmed.contains("[[") {
        return "extended_test_[[";
    }
    if trimmed.contains("((") || trimmed.contains("$[") {
        return "arithmetic";
    }
    if trimmed.contains("<<") || trimmed.contains("<<<") {
        return "heredoc_or_herestring";
    }
    if trimmed.contains("case ") || trimmed.contains(";&") || trimmed.contains(";;&") {
        return "case_statement";
    }
    if trimmed.contains("select ") {
        return "select_loop";
    }
    if trimmed.contains("function ") || trimmed.contains("()") {
        return "function_def";
    }
    if trimmed.contains("${") {
        return "param_expansion";
    }
    if trimmed.contains("<(") || trimmed.contains(">(") {
        return "process_substitution";
    }
    if trimmed.contains("declare")
        || trimmed.contains("local")
        || trimmed.contains("export")
        || trimmed.contains("typeset")
        || trimmed.contains("readonly")
        || trimmed.contains("=(")
    {
        return "declaration_or_array";
    }
    if trimmed.contains("&>")
        || trimmed.contains(">&")
        || trimmed.contains("<&")
        || trimmed.contains("<>")
        || trimmed.contains(">|")
        || trimmed.contains('{') && (trimmed.contains("}>") || trimmed.contains("}<"))
    {
        return "redirection";
    }
    if trimmed.contains("$'") || trimmed.contains("$\"") {
        return "dollar_quoting";
    }
    if matches!(err, ParseError::Tokenizing { .. }) {
        return "tokenizer_other";
    }
    "parser_other"
}

/// Categorize a false-accept (invalid input accepted by `brush-parser`) using `mvdan/sh`'s error text.
fn classify_false_accept(input: &str, expected_err: &str) -> &'static str {
    let err = expected_err.to_ascii_lowercase();
    if err.contains("invalid utf-8") {
        return "invalid_utf8";
    }
    if err.contains("bash") || err.contains("posix") || err.contains("feature") {
        return "dialect_restriction";
    }
    if err.contains("unclosed") || err.contains("reached eof") || err.contains("heredoc") {
        return "unclosed_or_heredoc";
    }
    if err.contains("[[") || err.contains("]]") || input.contains("[[") {
        return "extended_test_[[";
    }
    if err.contains("arithm") || err.contains("((") || err.contains("))") || input.contains("((") {
        return "arithmetic";
    }
    if err.contains("${") || err.contains("parameter") || input.contains("${") {
        return "param_expansion";
    }
    if err.contains("redirect") || err.contains("fd") || err.contains("<<") {
        return "redirection_or_heredoc";
    }
    if err.contains("case") || err.contains("esac") || err.contains(";;") {
        return "case_statement";
    }
    if err.contains("function") || err.contains("()") {
        return "function_def";
    }
    if err.contains("array")
        || err.contains("declare")
        || err.contains("assign")
        || err.contains("= ")
    {
        return "assignment_or_array";
    }
    if err.contains("statement")
        || err.contains("reserved")
        || err.contains("clause")
        || err.contains("for ")
        || err.contains("if ")
        || err.contains("while ")
        || err.contains("until ")
        || err.contains("then")
        || err.contains("do")
        || err.contains("done")
        || err.contains("fi")
    {
        return "compound_or_reserved_word";
    }
    "syntax_other"
}

fn print_category_summary(title: &str, buckets: &BTreeMap<&'static str, Vec<String>>) {
    let mut sorted: Vec<(&&'static str, &Vec<String>)> = buckets.iter().collect();
    sorted.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(b.0)));

    println!("  {title}:");
    for (cat, items) in sorted {
        println!("    - {cat}: {}", items.len());
        let sample_limit = if is_verbose() { items.len() } else { 3 };
        for sample in items.iter().take(sample_limit) {
            println!("        {sample}");
        }
    }
}

#[test]
fn mvdan_bash_filetests_scorecard() -> Result<()> {
    let entries: Vec<FileTestEntry> = serde_json::from_str(FILETESTS_JSON)?;
    assert!(!entries.is_empty(), "filetests.json must not be empty");

    let options = ParserOptions::default();

    let mut total_inputs = 0usize;
    let mut valid_total = 0usize;
    let mut valid_passed = 0usize;
    let mut err_total = 0usize;
    let mut err_rejected = 0usize;
    let mut skipped_entries = 0usize;

    let mut false_rejects: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let mut false_accepts: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();

    for entry in &entries {
        match entry.bash_expect.as_str() {
            "ok" => {
                for (alt_idx, input) in entry.inputs.iter().enumerate() {
                    total_inputs += 1;
                    valid_total += 1;
                    match parse_str(input, &options) {
                        Ok(_) => valid_passed += 1,
                        Err(err) => {
                            let cat = classify_false_reject(input, &err);
                            false_rejects.entry(cat).or_default().push(format!(
                                "[#{}:{} ({})] input={} err={err}",
                                entry.index,
                                alt_idx,
                                entry.group,
                                truncate_debug(input, 80)
                            ));
                        }
                    }
                }
            }
            "err" => {
                for (alt_idx, input) in entry.inputs.iter().enumerate() {
                    total_inputs += 1;
                    err_total += 1;
                    if parse_str(input, &options).is_err() {
                        err_rejected += 1;
                    } else {
                        let cat = classify_false_accept(input, &entry.bash_err);
                        false_accepts.entry(cat).or_default().push(format!(
                            "[#{}:{} ({})] input={} mvdan_err={:?}",
                            entry.index,
                            alt_idx,
                            entry.group,
                            truncate_debug(input, 80),
                            entry.bash_err
                        ));
                    }
                }
            }
            _ => {
                skipped_entries += 1;
            }
        }
    }

    let valid_failed = valid_total - valid_passed;
    let err_false_accept = err_total - err_rejected;
    let overall_passed = valid_passed + err_rejected;

    println!("\n=== mvdan/sh Bash filetests Scorecard ===");
    println!(
        "Entries: {} (skipped for Bash: {skipped_entries}), Total Bash inputs: {total_inputs}",
        entries.len()
    );
    println!(
        "Valid Bash inputs:   {valid_passed}/{valid_total} passed ({:.2}%), {valid_failed} false rejects",
        pct(valid_passed, valid_total)
    );
    println!(
        "Invalid Bash inputs: {err_rejected}/{err_total} rejected ({:.2}%), {err_false_accept} false accepts",
        pct(err_rejected, err_total)
    );
    println!(
        "Combined accuracy:   {overall_passed}/{total_inputs} ({:.2}%)",
        pct(overall_passed, total_inputs)
    );
    print_category_summary("False rejects by category", &false_rejects);
    if !false_accepts.is_empty() {
        print_category_summary("False accepts by category", &false_accepts);
    }

    // Phase 1 baseline floor (to be ratcheted up in Phases 2-6).
    assert!(
        valid_total >= 750,
        "expected >=750 valid Bash filetest inputs, got {valid_total}"
    );
    assert!(
        valid_passed >= 729,
        "Bash valid filetests regressed below Phase 1 baseline floor: {valid_passed}/{valid_total}"
    );
    assert!(
        err_rejected >= 37,
        "Bash invalid filetests regressed below Phase 1 baseline floor: {err_rejected}/{err_total}"
    );

    Ok(())
}

#[test]
fn mvdan_bash_err_cases_scorecard() -> Result<()> {
    let entries: Vec<ErrCaseEntry> = serde_json::from_str(ERR_CASES_JSON)?;
    assert!(!entries.is_empty(), "err_cases.json must not be empty");

    let options = ParserOptions::default();

    let mut total_bash_err = 0usize;
    let mut rejected = 0usize;
    let mut non_bash_err = 0usize;
    let mut false_accepts: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();

    for entry in &entries {
        if !entry.bash_should_err {
            non_bash_err += 1;
            continue;
        }
        total_bash_err += 1;
        let result = if entry.input_bytes.is_empty() {
            parse_str(&entry.input, &options)
        } else {
            parse_bytes(&entry.input_bytes, &options)
        };
        if result.is_err() {
            rejected += 1;
        } else {
            let expected = if entry.bash_expected_err.is_empty() {
                &entry.expected_err
            } else {
                &entry.bash_expected_err
            };
            let cat = classify_false_accept(&entry.input, expected);
            false_accepts.entry(cat).or_default().push(format!(
                "[#{} ({})] input={} mvdan_err={expected:?}",
                entry.index,
                entry.lang,
                truncate_debug(&entry.input, 80)
            ));
        }
    }

    let false_accept_count = total_bash_err - rejected;
    println!("\n=== mvdan/sh Bash err_cases Scorecard ===");
    println!(
        "Total err_cases entries: {} (Bash should_err: {total_bash_err}, non-Bash: {non_bash_err})",
        entries.len()
    );
    println!(
        "Bash error rejection: {rejected}/{total_bash_err} rejected ({:.2}%), {false_accept_count} false accepts",
        pct(rejected, total_bash_err)
    );
    print_category_summary("False accepts by category", &false_accepts);

    // Phase 1 baseline floor (to be ratcheted up in Phases 2-6).
    assert!(
        total_bash_err >= 380,
        "expected >=380 Bash err_cases, got {total_bash_err}"
    );
    assert!(
        rejected >= 270,
        "Bash err_cases regressed below Phase 1 baseline floor: {rejected}/{total_bash_err}"
    );

    Ok(())
}

#[test]
#[allow(clippy::too_many_lines)]
fn mvdan_posix_filetests_and_err_scorecard() -> Result<()> {
    let file_entries: Vec<FileTestEntry> = serde_json::from_str(FILETESTS_JSON)?;
    let err_entries: Vec<ErrCaseEntry> = serde_json::from_str(ERR_CASES_JSON)?;

    let options = ParserOptions {
        sh_mode: true,
        ..Default::default()
    };

    let mut valid_total = 0usize;
    let mut valid_passed = 0usize;
    let mut file_err_total = 0usize;
    let mut file_err_rejected = 0usize;
    let mut false_rejects: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let mut file_false_accepts: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();

    for entry in &file_entries {
        match entry.posix_expect.as_str() {
            "ok" => {
                for (alt_idx, input) in entry.inputs.iter().enumerate() {
                    valid_total += 1;
                    match parse_str(input, &options) {
                        Ok(_) => valid_passed += 1,
                        Err(err) => {
                            let cat = classify_false_reject(input, &err);
                            false_rejects.entry(cat).or_default().push(format!(
                                "[#{}:{}] input={} err={err}",
                                entry.index,
                                alt_idx,
                                truncate_debug(input, 80)
                            ));
                        }
                    }
                }
            }
            "err" => {
                for (alt_idx, input) in entry.inputs.iter().enumerate() {
                    file_err_total += 1;
                    if parse_str(input, &options).is_err() {
                        file_err_rejected += 1;
                    } else {
                        let cat = classify_false_accept(input, &entry.posix_err);
                        file_false_accepts.entry(cat).or_default().push(format!(
                            "[#{}:{}] input={} mvdan_err={:?}",
                            entry.index,
                            alt_idx,
                            truncate_debug(input, 80),
                            entry.posix_err
                        ));
                    }
                }
            }
            _ => {}
        }
    }

    let mut err_case_total = 0usize;
    let mut err_case_rejected = 0usize;
    let mut err_false_accepts: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();

    for entry in &err_entries {
        if !entry.posix_should_err {
            continue;
        }
        err_case_total += 1;
        let result = if entry.input_bytes.is_empty() {
            parse_str(&entry.input, &options)
        } else {
            parse_bytes(&entry.input_bytes, &options)
        };
        if result.is_err() {
            err_case_rejected += 1;
        } else {
            let expected = if entry.posix_expected_err.is_empty() {
                &entry.expected_err
            } else {
                &entry.posix_expected_err
            };
            let cat = classify_false_accept(&entry.input, expected);
            err_false_accepts.entry(cat).or_default().push(format!(
                "[#{} ({})] input={} mvdan_err={expected:?}",
                entry.index,
                entry.lang,
                truncate_debug(&entry.input, 80)
            ));
        }
    }

    println!("\n=== mvdan/sh POSIX (sh_mode: true) Scorecard ===");
    println!(
        "POSIX filetests valid:   {valid_passed}/{valid_total} passed ({:.2}%), {} false rejects",
        pct(valid_passed, valid_total),
        valid_total - valid_passed
    );
    println!(
        "POSIX filetests invalid: {file_err_rejected}/{file_err_total} rejected ({:.2}%), {} false accepts",
        pct(file_err_rejected, file_err_total),
        file_err_total - file_err_rejected
    );
    println!(
        "POSIX err_cases:         {err_case_rejected}/{err_case_total} rejected ({:.2}%), {} false accepts",
        pct(err_case_rejected, err_case_total),
        err_case_total - err_case_rejected
    );
    print_category_summary("POSIX valid false rejects", &false_rejects);
    print_category_summary("POSIX filetests false accepts", &file_false_accepts);
    print_category_summary("POSIX err_cases false accepts", &err_false_accepts);

    // Phase 1 baseline floor (to be ratcheted up in Phases 2-6).
    assert!(
        valid_total >= 520,
        "expected >=520 valid POSIX filetest inputs, got {valid_total}"
    );
    assert!(
        valid_passed >= 507,
        "POSIX valid filetests regressed below Phase 1 baseline floor: {valid_passed}/{valid_total}"
    );
    assert!(
        file_err_rejected >= 41,
        "POSIX invalid filetests regressed below Phase 1 baseline floor: {file_err_rejected}/{file_err_total}"
    );
    assert!(
        err_case_rejected >= 254,
        "POSIX err_cases regressed below Phase 1 baseline floor: {err_case_rejected}/{err_case_total}"
    );

    Ok(())
}

#[test]
#[allow(clippy::too_many_lines)]
fn mvdan_print_baseline_scorecard() -> Result<()> {
    let fixture: PrintTestsFixture = serde_json::from_str(PRINT_TESTS_JSON)?;
    assert!(
        !fixture.cases.is_empty(),
        "print_tests.json cases must not be empty"
    );

    let options = ParserOptions::default();

    let total = fixture.cases.len();
    let mut parsed_ok = 0usize;
    let mut exact_match = 0usize;
    let mut trimmed_match = 0usize;
    let mut reparse_ok = 0usize;
    let mut reparse_idempotent = 0usize;
    let mut parse_failures = Vec::new();
    let mut reparse_failures = Vec::new();

    for case in &fixture.cases {
        match parse_str(&case.input, &options) {
            Ok(prog) => {
                parsed_ok += 1;
                let displayed = prog.to_string();
                if displayed == case.expected_default {
                    exact_match += 1;
                }
                if displayed.trim() == case.expected_default.trim() {
                    trimmed_match += 1;
                }
                match parse_str(&displayed, &options) {
                    Ok(reparsed) => {
                        reparse_ok += 1;
                        if reparsed.to_string() == displayed {
                            reparse_idempotent += 1;
                        }
                    }
                    Err(err) => {
                        reparse_failures.push(format!(
                            "[#{}] input={} printed={} err={err}",
                            case.index,
                            truncate_debug(&case.input, 60),
                            truncate_debug(&displayed, 60)
                        ));
                    }
                }
            }
            Err(err) => {
                parse_failures.push(format!(
                    "[#{}] input={} err={err}",
                    case.index,
                    truncate_debug(&case.input, 80)
                ));
            }
        }
    }

    let canonical_parse = parse_str(&fixture.canonical_sh, &options);
    let canonical_ok = canonical_parse.is_ok();
    let canonical_exact = canonical_parse
        .as_ref()
        .is_ok_and(|p| p.to_string() == fixture.canonical_sh_expected_default);
    let canonical_reparse_idempotent = canonical_parse.as_ref().is_ok_and(|p| {
        let printed = p.to_string();
        parse_str(&printed, &options).is_ok_and(|rp| rp.to_string() == printed)
    });

    println!("\n=== mvdan/sh Printer Baseline Scorecard ===");
    println!("Total print_tests cases: {total} (+ canonical.sh)");
    println!(
        "Parsed OK:          {parsed_ok}/{total} ({:.2}%)",
        pct(parsed_ok, total)
    );
    println!(
        "Exact Display match:{exact_match}/{total} ({:.2}%)",
        pct(exact_match, total)
    );
    println!(
        "Trimmed match:      {trimmed_match}/{total} ({:.2}%)",
        pct(trimmed_match, total)
    );
    println!(
        "Re-parse OK:        {reparse_ok}/{parsed_ok} ({:.2}% of parsed)",
        pct(reparse_ok, parsed_ok)
    );
    println!(
        "Display idempotent: {reparse_idempotent}/{parsed_ok} ({:.2}% of parsed)",
        pct(reparse_idempotent, parsed_ok)
    );
    println!(
        "canonical.sh:       parsed_ok={canonical_ok}, exact_match={canonical_exact}, reparse_idempotent={canonical_reparse_idempotent}"
    );
    if !parse_failures.is_empty() {
        let limit = if is_verbose() {
            parse_failures.len()
        } else {
            5
        };
        println!("  Sample print_tests parse failures ({}):", parse_failures.len());
        for f in parse_failures.iter().take(limit) {
            println!("    {f}");
        }
    }
    if !reparse_failures.is_empty() {
        let limit = if is_verbose() {
            reparse_failures.len()
        } else {
            5
        };
        println!(
            "  Sample Display re-parse failures ({}):",
            reparse_failures.len()
        );
        for f in reparse_failures.iter().take(limit) {
            println!("    {f}");
        }
    }

    // Phase 1 baseline floor (to be ratcheted up in Phases 2-6).
    assert!(total >= 500, "expected >=500 print_tests cases, got {total}");
    assert!(
        parsed_ok >= 490,
        "print_tests parse rate regressed below Phase 1 baseline floor: {parsed_ok}/{total}"
    );
    assert!(
        reparse_ok >= 456,
        "print_tests re-parse rate regressed below Phase 1 baseline floor: {reparse_ok}/{parsed_ok}"
    );
    assert!(canonical_ok, "canonical.sh should parse cleanly");

    Ok(())
}

#[test]
fn mvdan_auxiliary_fixtures_load() -> Result<()> {
    let simplify: Vec<SimplifyTestEntry> = serde_json::from_str(SIMPLIFY_TESTS_JSON)?;
    let quote: Vec<QuoteTestEntry> = serde_json::from_str(QUOTE_TESTS_JSON)?;
    let braces: Vec<BracesTestEntry> = serde_json::from_str(BRACES_TESTS_JSON)?;

    println!("\n=== mvdan/sh Auxiliary Fixtures Loaded ===");
    println!("simplify_tests.json: {} entries", simplify.len());
    println!("quote_tests.json:    {} entries", quote.len());
    println!("braces_tests.json:   {} entries", braces.len());

    assert!(!simplify.is_empty(), "simplify_tests.json must not be empty");
    assert!(!quote.is_empty(), "quote_tests.json must not be empty");
    assert!(!braces.is_empty(), "braces_tests.json must not be empty");

    Ok(())
}
