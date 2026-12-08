//! Tests of the whole pipeline: parsing, budgets and limits, threads, output format, `why`.

use std::fs;

use super::parse::{MAX_THREADS, thread_count};
use super::*;
use crate::config::PartialConfig;
use crate::graph::{self, propagate};
use crate::testing::{ERRORS, scan_default, scan_files, write_files};
use crate::{ScanRequest, scan};

const HANDLER: &str = "from app.errors import NotFound\n\ndef handler():\n    raise NotFound()\n";

#[test]
fn syntax_errors_are_analysed_as_far_as_they_parse() {
    let broken = "from app.errors import NotFound\n\ndef ok():\n    raise NotFound()\n\ndef broken(:\n    x = (\n";
    let scanned = scan_default(&[("app/errors.py", ERRORS), ("app/broken.py", broken)]);
    scanned.expect("app.broken:ok", &["NotFound"]);
    assert_eq!(scanned.diagnostics(DiagnosticKind::Syntax), 1);
    let diagnostic = scanned.report.diagnostics.iter().find(|item| item.kind == DiagnosticKind::Syntax).unwrap();
    assert_eq!(diagnostic.path.as_deref(), Some("app/broken.py"));
    assert!(diagnostic.line.is_some());
}

#[test]
fn binary_and_oversize_files_are_skipped() {
    let directory = tempfile::tempdir().unwrap();
    write_files(directory.path(), &[("app/errors.py", ERRORS), ("app/handler.py", HANDLER)]);
    fs::write(directory.path().join("app/binary.py"), [0xff, 0xfe, 0x00, 0x80, 0x81, 0x00]).unwrap();
    fs::write(directory.path().join("app/big.py"), "x = 1\n".repeat(50_000)).unwrap();
    let request = ScanRequest {
        root: directory.path().to_path_buf(),
        config_file: None,
        overrides: Some(PartialConfig { max_file_size: Some(100_000), ..PartialConfig::default() }),
    };
    let report = scan(&request);
    assert_eq!(report.stats.files, 2);
    assert_eq!(report.stats.files_skipped, 2);
    assert_eq!(report.diagnostics.iter().filter(|item| item.kind == DiagnosticKind::Skipped).count(), 2);
    assert!(report.map.functions.contains_key("app.handler:handler"));
}

/// Every adversarial input of the guard's table, parsed by real workers: the scan completes, the rejected
/// ones are skipped and the rest (including everything at the guard's limits at once) is parsed.
#[test]
fn adversarial_inputs_do_not_overflow() {
    let cases = crate::scan::guard::adversarial::cases();
    let mut files: Vec<(String, String)> =
        vec![("app/errors.py".into(), ERRORS.into()), ("app/handler.py".into(), HANDLER.into())];
    for (name, source, _) in &cases {
        files.push((format!("app/{name}.py"), source.clone()));
    }
    let borrowed: Vec<(&str, &str)> = files.iter().map(|(path, source)| (path.as_str(), source.as_str())).collect();
    let scanned = scan_files(&borrowed, PartialConfig { max_file_size: Some(4 << 20), ..PartialConfig::default() });
    scanned.expect("app.handler:handler", &["NotFound"]);
    let rejected = cases.iter().filter(|(_, _, rejected)| *rejected).count() as u32;
    assert_eq!(scanned.report.stats.files_skipped, rejected, "{:#?}", scanned.report.diagnostics);
    assert_eq!(scanned.report.stats.files as usize, files.len() - rejected as usize);
}

/// `errata why` follows handler order, swallowing decorators and raising parameters like the map does.
#[test]
fn why_follows_handlers_decorators_and_raising_parameters() {
    let source = r"
from toolbox.exceptions import catch_exception
from app.errors import NotFound, ListingNotFound, Conflict

def raises(kind):
    if kind:
        raise ListingNotFound()
    raise Conflict()

def ordered():
    try:
        raises(1)
    except NotFound:
        raise
    except Exception:
        pass

@catch_exception(exception=Conflict)
def decorated():
    raises(1)

def fail_with(error):
    raise error

def caller():
    fail_with(NotFound())
";
    let directory = tempfile::tempdir().unwrap();
    write_files(
        directory.path(),
        &[
            ("app/errors.py", ERRORS),
            ("app/mod.py", source),
            ("errata.toml", "swallowing-decorators = [\"toolbox.exceptions.catch_exception\"]\n"),
        ],
    );
    let request = ScanRequest { root: directory.path().to_path_buf(), ..ScanRequest::default() };
    let why = |function: &str| {
        let query = crate::graph::explain::Query { function: function.into(), error: None };
        let (explanation, _) = crate::why(&request, &query);
        explanation
            .chains
            .iter()
            .map(|chain| {
                let steps: Vec<String> =
                    chain.steps.iter().map(|step| format!("{}:{}:{:?}", step.function, step.line, step.kind)).collect();
                (chain.error.name.clone().unwrap_or_default(), steps)
            })
            .collect::<Vec<_>>()
    };
    // The re-raising `except NotFound` decides `ListingNotFound` before `except Exception` can swallow it.
    assert_eq!(
        why("app.mod:ordered"),
        [(
            "ListingNotFound".to_owned(),
            vec!["app.mod:ordered:12:Call".to_owned(), "app.mod:raises:7:Raise".to_owned()]
        )]
    );
    // The decorator swallows `Conflict` (and only it).
    let decorated = why("app.mod:decorated");
    assert_eq!(decorated.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["ListingNotFound"]);
    // The argument of a raising parameter is raised on behalf of the caller, on the line of the call.
    let caller = why("app.mod:caller");
    assert_eq!(caller.len(), 1);
    assert_eq!(caller[0].0, "NotFound");
    assert_eq!(caller[0].1.len(), 1);
    assert!(caller[0].1[0].starts_with("app.mod:caller:26:RaisingArgument"), "{caller:?}");
}

/// A tree whose graph is large (methods × subclasses): slow to build in a debug build.
fn wide_hierarchy(methods: usize, subclasses: usize) -> Vec<(String, String)> {
    let mut base = String::from("from fastapi import HTTPException\n\n");
    for method in 0..methods {
        base.push_str(&format!("class E{method}(HTTPException):\n    status_code = 400\n\n"));
    }
    base.push_str("class Base:\n");
    for method in 0..methods {
        base.push_str(&format!(
            "    def m{method}(self):\n        self.m{}()\n        raise E{method}()\n",
            (method + 1) % methods
        ));
    }
    let mut files = vec![("app/base.py".to_owned(), base)];
    for chunk in 0..subclasses.div_ceil(500) {
        let mut source = String::from("from app.base import Base\n");
        for index in chunk * 500..((chunk + 1) * 500).min(subclasses) {
            source.push_str(&format!("class S{index}(Base):\n    pass\n"));
        }
        files.push((format!("app/s{chunk}.py"), source));
    }
    files.push(("app/use.py".to_owned(), "from app.base import Base\ndef handler(b: Base):\n    b.m0()\n".to_owned()));
    files
}

fn scan_owned(files: &[(String, String)], overrides: PartialConfig) -> crate::testing::Scanned {
    let borrowed: Vec<(&str, &str)> = files.iter().map(|(path, source)| (path.as_str(), source.as_str())).collect();
    scan_files(&borrowed, overrides)
}

/// Spec 5: a scan returns within a small margin of `timeout-ms`, whatever stage it is in. Unbounded, this tree
/// takes about 0.7 s in a debug build (graph construction and propagation dominate).
#[test]
fn the_budget_bounds_graph_and_propagation() {
    let directory = tempfile::tempdir().unwrap();
    let files = wide_hierarchy(100, 1000);
    let borrowed: Vec<(&str, &str)> = files.iter().map(|(path, source)| (path.as_str(), source.as_str())).collect();
    write_files(directory.path(), &borrowed);
    for timeout in [50, 200] {
        let request = ScanRequest {
            root: directory.path().to_path_buf(),
            config_file: None,
            overrides: Some(PartialConfig { timeout_ms: Some(timeout), ..PartialConfig::default() }),
        };
        let start = Instant::now();
        let report = scan(&request);
        let elapsed = start.elapsed();
        assert!(elapsed < Duration::from_millis(timeout + 450), "{timeout} ms budget took {elapsed:?}");
        let timeouts = report.diagnostics.iter().filter(|item| item.kind == DiagnosticKind::Timeout).count();
        assert_eq!(timeouts, 1, "{:#?}", report.diagnostics);
        assert!(report.map.functions.is_empty());
    }
}

/// Spec 5: every input-dependent stage stops on an expired budget.
#[test]
fn every_stage_checks_the_budget() {
    let directory = tempfile::tempdir().unwrap();
    write_files(directory.path(), &[("app/errors.py", ERRORS), ("app/handler.py", HANDLER)]);
    let expired = Budget::expired_already();
    let mut diagnostics = Diagnostics::default();
    let discovered = discover::discover(directory.path(), &Config::default(), &mut diagnostics, &expired);
    assert!(matches!(discovered, Err(Stop::Timeout)));
    let graph = graph::Graph {
        nodes: vec![graph::GraphNode { func: 0, ctx: crate::scan::facts::NONE, emit: true }; 3],
        direct: vec![smallvec::smallvec![]; 3],
        pragma: vec![0; 3],
        masks: vec![graph::MaskSpec::default()],
        ..graph::Graph::default()
    };
    assert!(propagate::solve(&graph, 1, &[0], &expired).is_none());
}

/// Spec 5: hard limits stop the scan with an empty map and a `limit` diagnostic.
#[test]
fn hard_limits() {
    // Graph nodes: 10 methods × 10 subclasses is 110 nodes, over a cap lowered to 50 for the test.
    graph::TEST_NODE_CAP.with(|cap| cap.set(50));
    let scanned = scan_owned(&wide_hierarchy(10, 10), PartialConfig::default());
    graph::TEST_NODE_CAP.with(|cap| cap.set(graph::MAX_NODES));
    assert_eq!(scanned.diagnostics(DiagnosticKind::Limit), 1, "{:#?}", scanned.report.diagnostics);
    assert!(scanned.report.map.functions.is_empty());
    // The same tree fits under the real cap.
    let scanned = scan_owned(&wide_hierarchy(10, 10), PartialConfig::default());
    assert_eq!(scanned.diagnostics(DiagnosticKind::Limit), 0);
    assert!(!scanned.report.map.functions.is_empty());
    // Function-error pairs: 100 methods × 1000 subclasses list about ten million.
    let scanned = scan_owned(&wide_hierarchy(100, 1000), PartialConfig::default());
    assert_eq!(scanned.diagnostics(DiagnosticKind::Limit), 1, "{:#?}", scanned.report.diagnostics);
    assert!(scanned.report.map.functions.is_empty());
    // Files: one more than max-files.
    let scanned = scan_files(
        &[("app/errors.py", ERRORS), ("app/handler.py", HANDLER), ("app/other.py", "")],
        PartialConfig { max_files: Some(2), ..PartialConfig::default() },
    );
    assert_eq!(scanned.diagnostics(DiagnosticKind::Limit), 1);
    assert!(scanned.report.map.functions.is_empty());
}

/// Spec 5: the thread count is clamped to the number of files and to 64.
#[test]
fn thread_count_is_clamped() {
    let config = Config { threads: 1000, ..Config::default() };
    assert_eq!(thread_count(&config, 3), 3);
    assert_eq!(thread_count(&config, 500), MAX_THREADS);
    assert_eq!(thread_count(&Config { threads: 2, ..Config::default() }, 500), 2);
    assert_eq!(thread_count(&config, 0), 1);
}

/// A stress case: name, files, the function that must raise `NotFound`.
type ResolutionCase<'a> = (&'a str, Vec<(&'a str, &'a str)>, &'a str);

/// Spec 5: name resolution is memoised and cycle-cut; none of these is superlinear in the number of bindings.
/// Before, the first took O(2^k) for k reassignments (k = 20 did not finish), the second 32^10 evaluations and
/// the third O(subclasses²) per call site.
#[test]
fn resolution_is_not_superlinear() {
    let models = "class Select:\n    def where(self, *conditions) -> \"Select\":\n        return self\n\n    \
                      def run(self):\n        raise NotFound()\n\n\ndef select(entity) -> Select:\n    \
                      return Select()\n\nfrom app.errors import NotFound\n";
    let mut query = String::from("from app.models import select\n\ndef query(f):\n    q = select(f)\n");
    for index in 0..60 {
        query.push_str(&format!("    if f.a{index}:\n        q = q.where(f.c{index})\n"));
    }
    query.push_str("    return q.run()\n");
    let mut fan = String::from("from app.errors import NotFound\n\ndef fan(c):\n    x0 = NotFound\n");
    for level in 1..=10 {
        fan.push_str(&format!("    x{level} = {}\n", vec![format!("x{}", level - 1); 32].join(" or ")));
        fan.push_str(&format!("    x{level} = x{level}\n"));
    }
    fan.push_str("    raise x10()\n");
    let mut subclasses = String::from("from app.base import Base\n");
    for index in 0..2000 {
        subclasses.push_str(&format!("class S{index}(Base):\n    def m(self):\n        return {index}\n"));
    }
    let mut uses = String::from("from app.base import Base\n");
    for index in 0..100 {
        uses.push_str(&format!("def use{index}(x: Base):\n    return x.m()\n"));
    }
    let base = "from app.errors import NotFound\n\nclass Base:\n    def m(self):\n        raise NotFound()\n";
    let cases: [ResolutionCase<'_>; 3] = [
        ("reassignments", vec![("app/models.py", models), ("app/query.py", &query)], "app.query:query"),
        ("alternatives", vec![("app/fan.py", &fan)], "app.fan:fan"),
        (
            "subclasses",
            vec![("app/base.py", base), ("app/subs.py", &subclasses), ("app/uses.py", &uses)],
            "app.uses:use7",
        ),
    ];
    for (name, mut files, key) in cases {
        files.push(("app/errors.py", ERRORS));
        let start = Instant::now();
        let scanned = scan_files(&files, PartialConfig::default());
        let elapsed = start.elapsed();
        assert!(elapsed < Duration::from_secs(2), "{name} took {elapsed:?}");
        scanned.expect(key, &["NotFound"]);
    }
}

#[test]
fn missing_root_yields_an_empty_map() {
    let directory = tempfile::tempdir().unwrap();
    let report = scan(&ScanRequest { root: directory.path().join("missing"), ..ScanRequest::default() });
    assert!(report.map.functions.is_empty());
    assert_eq!(report.diagnostics[0].kind, DiagnosticKind::Io);
}

#[test]
fn an_expired_budget_returns_an_empty_map() {
    let directory = tempfile::tempdir().unwrap();
    let mut files: Vec<(String, String)> = vec![("app/errors.py".into(), ERRORS.into())];
    for index in 0..200 {
        files.push((format!("app/handler{index}.py"), HANDLER.repeat(20)));
    }
    let borrowed: Vec<(&str, &str)> = files.iter().map(|(path, source)| (path.as_str(), source.as_str())).collect();
    write_files(directory.path(), &borrowed);
    let request = ScanRequest {
        root: directory.path().to_path_buf(),
        config_file: None,
        overrides: Some(PartialConfig { timeout_ms: Some(1), threads: Some(1), ..PartialConfig::default() }),
    };
    let report = scan(&request);
    assert!(report.map.functions.is_empty());
    assert!(report.diagnostics.iter().any(|item| item.kind == DiagnosticKind::Timeout));
}

#[test]
fn output_is_independent_of_thread_count() {
    let mut files: Vec<(String, String)> = vec![("app/errors.py".into(), ERRORS.into())];
    for index in 0..60 {
        let source = format!(
            "from app.errors import NotFound, Conflict\nfrom fastapi import HTTPException\n\
                 from app import m{next}\n\ndef f{index}(x):\n    if x:\n        raise Conflict()\n    \
                 raise HTTPException(status_code=4{rem:02}, detail='d{rem}')\n\ndef g{index}():\n    m{next}.f{next}(1)\n",
            next = (index + 1) % 60,
            rem = index % 7,
        );
        files.push((format!("app/m{index}.py"), source));
    }
    let borrowed: Vec<(&str, &str)> = files.iter().map(|(path, source)| (path.as_str(), source.as_str())).collect();
    let one = scan_files(&borrowed, PartialConfig { threads: Some(1), ..PartialConfig::default() });
    let eight = scan_files(&borrowed, PartialConfig { threads: Some(8), ..PartialConfig::default() });
    assert_eq!(one.report.map, eight.report.map);
    assert_eq!(one.report.map.to_json(), eight.report.map.to_json());
    assert_eq!(eight.report.stats.threads, 8);
    assert_eq!(one.report.stats.threads, 1);
    assert_eq!(one.report.diagnostics, eight.report.diagnostics);
}

/// Spec 3: sorted errors, sorted keys, sorted unique indices, only non-empty sets, inline de-duplication.
#[test]
fn output_format() {
    let source = r#"
from fastapi import HTTPException
from app.errors import NotFound, Conflict

def a():
    raise HTTPException(status_code=404, detail="Same")

def b():
    raise HTTPException(404, "Same")

def c(x):
    if x:
        raise Conflict()
    raise NotFound()
    a()

def empty():
    return 1
"#;
    let scanned = scan_default(&[("app/errors.py", ERRORS), ("app/mod.py", source)]);
    let map = &scanned.report.map;
    assert_eq!(map.version, 1);
    let mut sorted = map.errors.clone();
    sorted.sort();
    assert_eq!(map.errors, sorted);
    assert_eq!(map.errors.iter().filter(|entry| entry.name.is_none()).count(), 1);
    for indices in map.functions.values() {
        assert_ne!(indices.len(), 0);
        assert!(indices.windows(2).all(|pair| pair[0] < pair[1]));
    }
    assert!(!map.functions.contains_key("app.mod:empty"));
    scanned.expect("app.mod:c", &["404:Same", "Conflict", "NotFound"]);
    let inline = scanned.entry("404:Same");
    assert_eq!((inline.module.as_ref(), inline.code.as_ref(), inline.bases.len()), (None, None, 0));
    let json: serde_json::Value = serde_json::from_str(&map.to_json()).unwrap();
    assert!(json["functions"]["app.mod:a"].is_array());
    let stats = scanned.report.stats;
    assert_eq!((stats.files, stats.functions, stats.classes), (2, 5, 5));
    assert_eq!(stats.raise_sites, 4);
    assert!(stats.call_sites >= 5 && stats.call_sites_resolved >= 1);
    assert!(stats.bytes > 0 && stats.threads >= 1);
}

#[test]
fn diagnostics_are_capped() {
    let mut diagnostics = Diagnostics::default();
    for index in 0..1000 {
        diagnostics.push(DiagnosticKind::Syntax, None, Some(index), "x".to_owned());
    }
    let items = diagnostics.finish();
    assert_eq!(items.len(), MAX_DIAGNOSTICS);
    assert_eq!(items.last().map(|item| item.kind), Some(DiagnosticKind::Truncated));
}

#[test]
fn configuration_file_is_used() {
    let directory = tempfile::tempdir().unwrap();
    write_files(
        directory.path(),
        &[
            ("app/errors.py", ERRORS),
            ("app/handler.py", HANDLER),
            ("other/x.py", HANDLER),
            ("pyproject.toml", "[tool.errata]\ninclude = [\"app\"]\ncode-style = \"screaming-snake\"\n"),
        ],
    );
    let report = scan(&ScanRequest { root: directory.path().to_path_buf(), ..ScanRequest::default() });
    assert_eq!(report.stats.files, 2);
    let entry = report.map.errors.iter().find(|entry| entry.name.as_deref() == Some("NotFound")).unwrap();
    assert_eq!(entry.code.as_deref(), Some("NOT_FOUND"));
}

#[test]
fn why_explains_a_chain() {
    let directory = tempfile::tempdir().unwrap();
    let api = "from app import handler\n\ndef route():\n    helper()\n\ndef helper():\n    handler.handler()\n";
    write_files(directory.path(), &[("app/errors.py", ERRORS), ("app/handler.py", HANDLER), ("app/api.py", api)]);
    let request = ScanRequest { root: directory.path().to_path_buf(), ..ScanRequest::default() };
    let query = crate::graph::explain::Query { function: "app.api:route".into(), error: Some("NotFound".into()) };
    let (explanation, report) = crate::why(&request, &query);
    assert!(explanation.found);
    assert_eq!(explanation.chains.len(), 1, "{report:#?}");
    let steps: Vec<(&str, u32)> =
        explanation.chains[0].steps.iter().map(|step| (step.function.as_str(), step.line)).collect();
    assert_eq!(steps, [("app.api:route", 4), ("app.api:helper", 7), ("app.handler:handler", 4)]);
    let missing = crate::graph::explain::Query { function: "app.api:nope".into(), error: None };
    assert!(!crate::why(&request, &missing).0.found);
}
