use crate::contract::schema::{HardGateSpec, ResultAdapter};
use crate::gate::runner::RunnerOutput;
use crate::types::CheckResult;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestCaseObservation {
    pub name: String,
    pub passed: bool,
    pub skipped: bool,
    pub output: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassifiedGateResult {
    pub result: CheckResult,
    pub category: String,
    pub summary: String,
    pub tests_executed: u64,
    pub tests_passed: u64,
    pub tests_failed: u64,
    pub tests_skipped: u64,
    pub observed_tests: Vec<TestCaseObservation>,
}

pub fn classify_gate_output(gate: &HardGateSpec, out: &RunnerOutput) -> ClassifiedGateResult {
    if out.timed_out {
        return ClassifiedGateResult {
            result: CheckResult::Fail,
            category: "TIMEOUT".to_string(),
            summary: format!("gate '{}' timed out after {}s", gate.id, gate.timeout_sec),
            tests_executed: 0,
            tests_passed: 0,
            tests_failed: 0,
            tests_skipped: 0,
            observed_tests: Vec::new(),
        };
    }

    match gate.result_adapter {
        ResultAdapter::ExitStatus => {
            if out.exit_code == Some(gate.expect_exit_code) {
                ClassifiedGateResult {
                    result: CheckResult::Pass,
                    category: "PASS".to_string(),
                    summary: format!("exit code {} matched", gate.expect_exit_code),
                    tests_executed: 0,
                    tests_passed: 0,
                    tests_failed: 0,
                    tests_skipped: 0,
                    observed_tests: Vec::new(),
                }
            } else {
                ClassifiedGateResult {
                    result: CheckResult::Fail,
                    category: "EXIT_CODE_MISMATCH".to_string(),
                    summary: format!(
                        "expected exit {}, got {:?}",
                        gate.expect_exit_code, out.exit_code
                    ),
                    tests_executed: 0,
                    tests_passed: 0,
                    tests_failed: 0,
                    tests_skipped: 0,
                    observed_tests: Vec::new(),
                }
            }
        }
        ResultAdapter::GoTestJson => classify_go_test_json(gate, out),
        ResultAdapter::CargoTest => classify_cargo_test(gate, out),
        ResultAdapter::JsonReport => classify_json_report(gate, out),
    }
}

#[derive(Debug, Deserialize)]
struct GoTestEvent {
    #[serde(rename = "Action")]
    action: String,
    #[serde(rename = "Package", default)]
    package: String,
    #[serde(rename = "Test", default)]
    test: String,
    #[serde(rename = "Output", default)]
    output: String,
}

fn classify_go_test_json(gate: &HardGateSpec, out: &RunnerOutput) -> ClassifiedGateResult {
    let mut cases: BTreeMap<String, (Option<bool>, bool, String)> = BTreeMap::new();
    let mut parsed_lines = 0u64;

    for line in out.stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(ev) = serde_json::from_str::<GoTestEvent>(trimmed) else {
            continue;
        };
        parsed_lines += 1;
        if ev.test.is_empty() {
            continue;
        }
        let key = if ev.package.is_empty() {
            ev.test.clone()
        } else {
            format!("{}::{}", ev.package, ev.test)
        };
        let entry = cases.entry(key).or_insert((None, false, String::new()));
        match ev.action.as_str() {
            "output" => {
                if entry.2.len() < 4096 {
                    entry.2.push_str(&ev.output);
                }
            }
            "pass" => {
                entry.0 = Some(true);
            }
            "fail" => {
                entry.0 = Some(false);
            }
            "skip" => {
                entry.1 = true;
            }
            _ => {}
        }
    }

    if parsed_lines == 0 && out.exit_code != Some(0) {
        return ClassifiedGateResult {
            result: CheckResult::Fail,
            category: "COMPILE_OR_SETUP_ERROR".to_string(),
            summary: first_nonempty_line(&out.stderr, &out.stdout),
            tests_executed: 0,
            tests_passed: 0,
            tests_failed: 0,
            tests_skipped: 0,
            observed_tests: Vec::new(),
        };
    }

    evaluate_structured_tests(gate, out, cases)
}

fn classify_cargo_test(gate: &HardGateSpec, out: &RunnerOutput) -> ClassifiedGateResult {
    let mut cases: BTreeMap<String, (Option<bool>, bool, String)> = BTreeMap::new();
    let combined = format!("{}\n{}", out.stdout, out.stderr);

    for line in out.stdout.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("test ") {
            if let Some(name) = rest.strip_suffix(" ... ok") {
                cases.insert(name.trim().to_string(), (Some(true), false, String::new()));
            } else if let Some(name) = rest.strip_suffix(" ... FAILED") {
                cases.insert(name.trim().to_string(), (Some(false), false, combined.clone()));
            } else if let Some(name) = rest.strip_suffix(" ... ignored") {
                cases.insert(name.trim().to_string(), (None, true, String::new()));
            }
        }
    }

    if cases.is_empty() && out.exit_code != Some(0) {
        return ClassifiedGateResult {
            result: CheckResult::Fail,
            category: "COMPILE_OR_SETUP_ERROR".to_string(),
            summary: first_nonempty_line(&out.stderr, &out.stdout),
            tests_executed: 0,
            tests_passed: 0,
            tests_failed: 0,
            tests_skipped: 0,
            observed_tests: Vec::new(),
        };
    }

    evaluate_structured_tests(gate, out, cases)
}

#[derive(Debug, Deserialize)]
struct GenericJsonTestReport {
    tests: Vec<GenericJsonTestCase>,
}

#[derive(Debug, Deserialize)]
struct GenericJsonTestCase {
    name: String,
    status: String,
    #[serde(default)]
    output: String,
}

fn classify_json_report(gate: &HardGateSpec, out: &RunnerOutput) -> ClassifiedGateResult {
    let Ok(report) = serde_json::from_str::<GenericJsonTestReport>(&out.stdout) else {
        return ClassifiedGateResult {
            result: CheckResult::Inconclusive,
            category: "MALFORMED_REPORT".to_string(),
            summary: "failed to parse json_report stdout".to_string(),
            tests_executed: 0,
            tests_passed: 0,
            tests_failed: 0,
            tests_skipped: 0,
            observed_tests: Vec::new(),
        };
    };

    let mut cases = BTreeMap::new();
    for tc in report.tests {
        let status = tc.status.to_ascii_lowercase();
        let entry = match status.as_str() {
            "pass" | "passed" | "ok" => (Some(true), false, tc.output),
            "fail" | "failed" => (Some(false), false, tc.output),
            "skip" | "skipped" | "ignored" => (None, true, tc.output),
            _ => (None, false, tc.output),
        };
        cases.insert(tc.name, entry);
    }

    evaluate_structured_tests(gate, out, cases)
}

fn evaluate_structured_tests(
    gate: &HardGateSpec,
    out: &RunnerOutput,
    cases: BTreeMap<String, (Option<bool>, bool, String)>,
) -> ClassifiedGateResult {
    let mut observed = Vec::new();
    let mut executed = 0u64;
    let mut passed = 0u64;
    let mut failed = 0u64;
    let mut skipped = 0u64;
    let mut passed_names = BTreeSet::new();
    let mut skipped_names = BTreeSet::new();
    let mut failed_names = BTreeSet::new();

    for (full_name, (outcome, is_skip, output)) in cases {
        let short_name = full_name
            .rsplit("::")
            .next()
            .unwrap_or(&full_name)
            .to_string();
        if is_skip {
            skipped += 1;
            skipped_names.insert(short_name.clone());
            skipped_names.insert(full_name.clone());
            observed.push(TestCaseObservation {
                name: full_name,
                passed: false,
                skipped: true,
                output,
            });
            continue;
        }
        match outcome {
            Some(true) => {
                executed += 1;
                passed += 1;
                passed_names.insert(short_name.clone());
                passed_names.insert(full_name.clone());
                observed.push(TestCaseObservation {
                    name: full_name,
                    passed: true,
                    skipped: false,
                    output,
                });
            }
            Some(false) => {
                executed += 1;
                failed += 1;
                failed_names.insert(short_name.clone());
                failed_names.insert(full_name.clone());
                observed.push(TestCaseObservation {
                    name: full_name,
                    passed: false,
                    skipped: false,
                    output,
                });
            }
            None => {}
        }
    }

    // Check required_tests strictly (T14: skipped or missing required test cannot pass!)
    for req in &gate.required_tests {
        if skipped_names.contains(req) {
            return ClassifiedGateResult {
                result: CheckResult::Fail,
                category: "REQUIRED_TEST_SKIPPED".to_string(),
                summary: format!("required test '{req}' was skipped"),
                tests_executed: executed,
                tests_passed: passed,
                tests_failed: failed,
                tests_skipped: skipped,
                observed_tests: observed,
            };
        }
        if failed_names.contains(req) {
            return ClassifiedGateResult {
                result: CheckResult::Fail,
                category: "ASSERTION_FAILED".to_string(),
                summary: format!("required test '{req}' failed"),
                tests_executed: executed,
                tests_passed: passed,
                tests_failed: failed,
                tests_skipped: skipped,
                observed_tests: observed,
            };
        }
        if !passed_names.contains(req) {
            return ClassifiedGateResult {
                result: CheckResult::Inconclusive,
                category: "MISSING_REQUIRED_TEST".to_string(),
                summary: format!("required test '{req}' did not execute"),
                tests_executed: executed,
                tests_passed: passed,
                tests_failed: failed,
                tests_skipped: skipped,
                observed_tests: observed,
            };
        }
    }

    let min_exec = gate.min_tests_executed.unwrap_or(1);
    if executed < min_exec {
        return ClassifiedGateResult {
            result: CheckResult::Inconclusive,
            category: "ZERO_OR_INSUFFICIENT_TESTS".to_string(),
            summary: format!("executed {executed} tests, minimum required is {min_exec}"),
            tests_executed: executed,
            tests_passed: passed,
            tests_failed: failed,
            tests_skipped: skipped,
            observed_tests: observed,
        };
    }

    if failed > 0 || out.exit_code != Some(gate.expect_exit_code) {
        return ClassifiedGateResult {
            result: CheckResult::Fail,
            category: if failed > 0 {
                "ASSERTION_FAILED".to_string()
            } else {
                "EXIT_CODE_MISMATCH".to_string()
            },
            summary: format!(
                "{failed} test(s) failed, exit_code={:?}",
                out.exit_code
            ),
            tests_executed: executed,
            tests_passed: passed,
            tests_failed: failed,
            tests_skipped: skipped,
            observed_tests: observed,
        };
    }

    ClassifiedGateResult {
        result: CheckResult::Pass,
        category: "PASS".to_string(),
        summary: format!("{passed} test(s) passed"),
        tests_executed: executed,
        tests_passed: passed,
        tests_failed: failed,
        tests_skipped: skipped,
        observed_tests: observed,
    }
}

fn first_nonempty_line(a: &str, b: &str) -> String {
    a.lines()
        .chain(b.lines())
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("command failed with no output")
        .to_string()
}
