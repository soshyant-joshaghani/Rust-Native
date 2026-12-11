"""rust-native-ctrl api: the API contract the frontend reads.

  api types     regenerate docs/frontend/api-endpoints.md and, when the Svelte site is installed, its TypeScript
  api spec      only write the OpenAPI document (--out to put it somewhere else)

The backend is the single source: the DTOs are its Rust structs, the specification is generated from the routes,
and the TypeScript and the endpoint index are generated from the specification. Run `api types` after changing a
route, a request or a response record, or an error code, and commit the two files it touches. The contract itself is
documented in docs/frontend/api-contract.md.
"""

from __future__ import annotations

import argparse
import subprocess
from pathlib import Path

from utils.api import generate
from utils.dev.cli import PROJECT, _rust_docker_argv, _rust_in_docker, _tool_argv

SPEC = Path("__temp__") / "openapi.json"
# The Svelte site is installed into frontend/web (`web use svelte`); until then there is nothing to type.
TYPES = Path("frontend") / "web" / "src" / "lib" / "api" / "schema.ts"
DOC = Path("docs") / "frontend" / "api-endpoints.md"

API_HELP = """usage: rust-native-ctrl.bat api {types,spec} ...

  api types               the specification, docs/frontend/api-endpoints.md and frontend/web/src/lib/api/schema.ts (when the site is installed)
  api spec [--out PATH]   only the OpenAPI document (default: __temp__/openapi.json)

The API binary writes the specification itself (`api --openapi <file>`): it builds the routes and stops, so neither
command needs a database, Redis or a free port.
"""


def _write_spec(out: Path) -> int:
    """Ask the backend binary for its own OpenAPI document."""
    if _rust_in_docker():
        # The container sees the project as /work, so write inside it and move the file.
        inside = "/work/__temp__/openapi.json"
        argv = _rust_docker_argv("run", "--bin", "api", "--", "--openapi", inside)
    else:
        argv = _tool_argv("cargo", "run", "--quiet", "--bin", "api", "--", "--openapi", str(out.resolve()))
    if not argv:
        return 1
    print(f"[rust-native] the backend is writing {out}")
    proc = subprocess.run(
        argv,
        cwd=PROJECT / "backend",
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    if proc.returncode != 0 or not out.exists():
        print(proc.stdout or "")
        print("[rust-native] the backend could not write the specification")
        return proc.returncode or 1
    return 0


def cmd_api_spec(args: argparse.Namespace) -> int:
    out = Path(args.out) if getattr(args, "out", None) else PROJECT / SPEC
    out.parent.mkdir(parents=True, exist_ok=True)
    code = _write_spec(out)
    if code == 0:
        print(f"[rust-native] {out}")
    return code


def cmd_api_types(args: argparse.Namespace) -> int:
    spec = PROJECT / SPEC
    spec.parent.mkdir(parents=True, exist_ok=True)
    code = _write_spec(spec)
    if code != 0:
        return code

    site_installed = (PROJECT / "frontend" / "web" / "src").is_dir()
    schemas, endpoints = generate.write_all(spec, PROJECT / TYPES if site_installed else None, PROJECT / DOC)
    if site_installed:
        print(f"[rust-native] {TYPES.as_posix()}  {schemas} types")
    else:
        print("[rust-native] no Svelte site in frontend/web yet: TypeScript skipped (docs only)")
    print(f"[rust-native] {DOC.as_posix()}  {endpoints} endpoints")
    print("[rust-native] commit both; docs/frontend/api-contract.md explains the contract they describe")
    return 0


def _api_help(args: argparse.Namespace) -> int:
    print(API_HELP)
    return 0


def build_api_subparser(sub: argparse._SubParsersAction) -> None:
    sp = sub.add_parser(
        "api",
        help="The API contract: regenerate the OpenAPI document, the frontend's TypeScript and the endpoint index",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=API_HELP,
    )
    sp.set_defaults(func=_api_help)
    actions = sp.add_subparsers(dest="api_action", required=False)

    types = actions.add_parser(
        "types",
        help="Regenerate the specification, docs/frontend/api-endpoints.md and frontend/web/src/lib/api/schema.ts",
    )
    types.set_defaults(func=cmd_api_types)

    spec = actions.add_parser("spec", help="Write only the OpenAPI document")
    spec.add_argument("--out", metavar="PATH", help=f"where to write it (default: {SPEC.as_posix()})")
    spec.set_defaults(func=cmd_api_spec)
