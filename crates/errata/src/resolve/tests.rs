//! Tests of name resolution: imports and re-exports, scopes and cycles, external paths, namespace packages.

use crate::config::PartialConfig;
use crate::testing::{ERRORS, scan_default, scan_files};

/// Spec 4.3: every import form, aliases, relative imports and re-exports through `__init__`.
#[test]
fn imports_and_reexports() {
    let files = [
        ("app/__init__.py", ""),
        ("app/errors.py", ERRORS),
        ("app/lib/__init__.py", "from app.lib.helpers import fail as reexported\nfrom .helpers import *\n"),
        ("app/lib/helpers.py", "from ..errors import NotFound\n\ndef fail():\n    raise NotFound()\n"),
        ("app/lib/deep/__init__.py", ""),
        ("app/lib/deep/mod.py", "from ...errors import Conflict\n\ndef deep():\n    raise Conflict()\n"),
        (
            "app/api.py",
            r"
import app.lib.deep.mod
import app.lib.helpers as h
from app.lib import reexported, fail as starred
from app.lib import helpers
from app.lib.deep import mod as deep_module
from . import errors

def dotted():
    app.lib.deep.mod.deep()

def aliased():
    h.fail()

def via_init():
    reexported()

def via_star():
    starred()

def module_from_package():
    helpers.fail()

def module_alias():
    deep_module.deep()

def relative_module():
    raise errors.BadRequest()
",
        ),
    ];
    let scanned = scan_default(&files);
    scanned.expect("app.api:dotted", &["Conflict"]);
    scanned.expect("app.api:aliased", &["NotFound"]);
    scanned.expect("app.api:via_init", &["NotFound"]);
    scanned.expect("app.api:via_star", &["NotFound"]);
    scanned.expect("app.api:module_from_package", &["NotFound"]);
    scanned.expect("app.api:module_alias", &["Conflict"]);
    scanned.expect("app.api:relative_module", &["BadRequest"]);
}

/// Spec 4.3: locals shadow globals, enclosing functions are searched, `global` escapes, cycles terminate.
#[test]
fn scopes_and_cycles() {
    let files = [
        ("app/errors.py", ERRORS),
        ("app/a.py", "from app.b import thing\n"),
        ("app/b.py", "from app.a import thing\n"),
        (
            "app/mod.py",
            r"
from app.errors import NotFound, Conflict
from app.a import thing

Error = NotFound

def shadowed():
    Error = Conflict
    raise Error()

def enclosing():
    LocalError = Conflict
    def inner():
        raise LocalError()
    return inner

def declared_global():
    global Error
    raise Error()

def cyclic():
    thing()
",
        ),
    ];
    let scanned = scan_default(&files);
    scanned.expect("app.mod:shadowed", &["Conflict"]);
    scanned.expect("app.mod:enclosing.<locals>.inner", &["Conflict"]);
    scanned.expect("app.mod:declared_global", &["NotFound"]);
    scanned.expect("app.mod:cyclic", &[]);
}

/// Spec 4.3: names leaving the tree resolve to their external dotted path (base classes through aliases).
#[test]
fn external_paths_through_aliases() {
    let files = [
        ("app/compat.py", "from starlette.exceptions import HTTPException as StarletteError\n"),
        (
            "app/mod.py",
            r"
import fastapi
from app.compat import StarletteError

class Gone(fastapi.HTTPException):
    STATUS_CODE = 410

class Teapot(StarletteError):
    status_code = 418

def handler():
    raise Gone()

def other():
    raise Teapot()
",
        ),
    ];
    let scanned = scan_default(&files);
    scanned.expect("app.mod:handler", &["Gone"]);
    scanned.expect("app.mod:other", &["Teapot"]);
    assert_eq!(scanned.entry("Teapot").status, 418);
}

/// Spec 4.1/4.3: `src` changes module names, and namespace packages (no `__init__`) still resolve.
#[test]
fn src_and_namespace_packages() {
    let files = [
        ("src/pkg/errors.py", ERRORS),
        ("src/pkg/sub/mod.py", "from pkg.errors import NotFound\n\ndef f():\n    raise NotFound()\n"),
        ("src/pkg/api.py", "import pkg.sub.mod\n\ndef g():\n    pkg.sub.mod.f()\n"),
    ];
    let scanned = scan_files(&files, PartialConfig { src: Some("src".into()), ..PartialConfig::default() });
    scanned.expect("pkg.api:g", &["NotFound"]);
}
