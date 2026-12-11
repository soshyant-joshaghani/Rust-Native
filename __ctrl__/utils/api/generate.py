"""The API contract, generated from the backend's own OpenAPI document.

The API binary writes the specification (``api --openapi <path>``, see ``backend/src/core/openapi.rs``) and this
module turns it into two artefacts the frontend developer reads:

  * ``frontend/src/lib/api/schema.ts``  - one TypeScript type per DTO, the envelope, the endpoint map, the code union
  * ``docs/frontend/api-endpoints.md``  - the endpoint index and the error-code catalogue

Nothing here depends on a package: the specification is JSON and TypeScript is text, so a type is never out of date
because an install was skipped. See docs/frontend/api-contract.md for the contract these files describe.

The document is OpenAPI 3.1 (aide + schemars): "or null" is ``"type": ["string", "null"]`` or an ``anyOf`` with a
``{"type": "null"}`` branch, and a single value is ``"const"``.
"""

from __future__ import annotations

import json
import re
from itertools import groupby
from pathlib import Path
from typing import Any

HEADER = """// Generated from the backend's OpenAPI document by `__ctrl__\\rust-native-ctrl.bat api types`. Do not edit by hand:
// the shapes come from the Rust request and response structs in backend/src, so a type that compiles here is a type
// the backend actually sends. Re-run that command after changing a route or a struct, and commit the result.
//
// The contract these types describe is docs/frontend/api-contract.md; the endpoint index is docs/frontend/api-endpoints.md.
"""

IDENTIFIER = re.compile(r"^[A-Za-z_$][A-Za-z0-9_$]*$")
METHODS = ("get", "post", "put", "patch", "delete")

# The document's `x-response-codes`, set before anything is rendered: an enum equal to it is written as the named
# `ResponseCode` union rather than a long inline list. See `read`.
_CODE_ENUM: tuple[str, ...] = ()


# --------------------------------------------------------------------------------------------------- the type mapper


def _ref_name(ref: str) -> str:
    return _safe_name(ref.rsplit("/", 1)[-1])


def _safe_name(name: str) -> str:
    return re.sub(r"[^A-Za-z0-9_$]", "_", name)


def _quote_key(key: str) -> str:
    return key if IDENTIFIER.match(key) else json.dumps(key)


def _is_null_branch(node: dict[str, Any]) -> bool:
    return node.get("type") == "null" or node.get("enum") == [None] or node.get("const", 0) is None


def ts_type(schema: dict[str, Any] | None, indent: str = "") -> str:
    """One OpenAPI schema node as a TypeScript type."""
    if schema is None or schema == {}:
        return "unknown"
    if schema is True:
        return "unknown"
    if "$ref" in schema:
        return _ref_name(schema["$ref"])

    nullable = bool(schema.get("nullable"))
    kind = schema.get("type")
    if isinstance(kind, list):
        nullable = nullable or "null" in kind
        rest = [k for k in kind if k != "null"]
        kind = rest[0] if len(rest) == 1 else None
        if len(rest) > 1:
            parts = [ts_type(dict(schema, type=k), indent) for k in rest]
            rendered = " | ".join(dict.fromkeys(parts))
            return f"{rendered} | null" if nullable else rendered

    branches = schema.get("oneOf") or schema.get("anyOf")
    if branches:
        real = [b for b in branches if not _is_null_branch(b)]
        nullable = nullable or len(real) != len(branches)
        parts = [ts_type(b, indent) for b in real] or ["unknown"]
        rendered = " | ".join(dict.fromkeys(parts))
        return f"{rendered} | null" if nullable else rendered
    if "allOf" in schema:
        rendered = " & ".join(ts_type(b, indent) for b in schema["allOf"])
        return f"{rendered} | null" if nullable else rendered

    if "const" in schema:
        rendered = json.dumps(schema["const"])
    elif enum := schema.get("enum"):
        values = [v for v in enum if v is not None]
        nullable = nullable or len(values) != len(enum)
        if not values:
            return "null"
        rendered = "ResponseCode" if tuple(values) == _CODE_ENUM else " | ".join(json.dumps(v) for v in values)
    elif kind == "array":
        item = ts_type(schema.get("items"), indent)
        rendered = f"({item})[]" if "|" in item or "&" in item else f"{item}[]"
    elif kind == "object" or "properties" in schema or "additionalProperties" in schema:
        rendered = _object_type(schema, indent)
    elif kind == "string":
        rendered = "Blob" if schema.get("format") == "binary" else "string"
    elif kind in ("integer", "number"):
        rendered = "number"
    elif kind == "boolean":
        rendered = "boolean"
    elif kind == "null":
        rendered = "null"
    else:
        rendered = "unknown"

    return f"{rendered} | null" if nullable and rendered != "null" else rendered


def _object_type(schema: dict[str, Any], indent: str) -> str:
    properties: dict[str, Any] = schema.get("properties") or {}
    extra = schema.get("additionalProperties")
    if not properties:
        if isinstance(extra, dict):
            return f"Record<string, {ts_type(extra, indent)}>"
        return "Record<string, unknown>"

    required = set(schema.get("required") or [])
    inner = indent + "  "
    lines: list[str] = []
    for name, node in properties.items():
        lines.extend(_doc_lines(node.get("description") if isinstance(node, dict) else None, inner))
        optional = "" if name in required else "?"
        lines.append(f"{inner}{_quote_key(name)}{optional}: {ts_type(node, inner)};")
    if isinstance(extra, dict):
        lines.append(f"{inner}[key: string]: {ts_type(extra, inner)};")
    body = "\n".join(lines)
    return "{\n" + body + f"\n{indent}}}"


def _doc_lines(description: str | None, indent: str) -> list[str]:
    if not description:
        return []
    text = " ".join(description.split()).replace("*/", "* /")
    if len(text) <= 110:
        return [f"{indent}/** {text} */"]
    words, line, out = text.split(" "), "", [f"{indent}/**"]
    for word in words:
        if line and len(line) + len(word) + 1 > 110:
            out.append(f"{indent} * {line}")
            line = word
        else:
            line = f"{line} {word}".strip()
    out.append(f"{indent} * {line}")
    out.append(f"{indent} */")
    return out


# --------------------------------------------------------------------------------------- reading the specification


def envelope_payload(schema: dict[str, Any] | None) -> dict[str, Any] | None:
    """The `data` schema inside a success envelope, or the schema itself when the route answers raw."""
    if not schema:
        return None
    properties = schema.get("properties") or {}
    if {"code", "data", "meta"} <= properties.keys():
        return properties["data"]
    return schema


def response_body(operation: dict[str, Any]) -> tuple[dict[str, Any] | None, str | None]:
    """The success body of an operation and its media type, unwrapped. (None, None) means no body at all."""
    for status in sorted(operation.get("responses") or {}):
        if not status.startswith("2"):
            continue
        content = (operation["responses"][status] or {}).get("content") or {}
        if "application/json" in content:
            return envelope_payload(content["application/json"].get("schema")), "application/json"
        for media_type, media in content.items():
            return media.get("schema"), media_type
    return None, None


def operations(spec: dict[str, Any]) -> list[dict[str, Any]]:
    """Every operation, flattened: path, method, the operation object and its parameters."""
    out: list[dict[str, Any]] = []
    for path, item in (spec.get("paths") or {}).items():
        shared = item.get("parameters") or []
        for method in METHODS:
            operation = item.get(method)
            if not operation:
                continue
            out.append(
                {
                    "path": path,
                    "method": method.upper(),
                    "id": operation.get("operationId") or f"{method}{_safe_name(path)}",
                    "operation": operation,
                    "parameters": shared + (operation.get("parameters") or []),
                }
            )
    return out


def _parameter_object(parameters: list[dict[str, Any]], where: str, indent: str) -> str | None:
    picked = [p for p in parameters if p.get("in") == where]
    if not picked:
        return None
    inner = indent + "  "
    lines = []
    for parameter in picked:
        lines.extend(_doc_lines(parameter.get("description"), inner))
        optional = "" if parameter.get("required") or where == "path" else "?"
        lines.append(f"{inner}{_quote_key(parameter['name'])}{optional}: {ts_type(parameter.get('schema'), inner)};")
    return "{\n" + "\n".join(lines) + f"\n{indent}}}"


def _request_body(operation: dict[str, Any], indent: str) -> str | None:
    body = operation.get("requestBody")
    if not body:
        return None
    content = body.get("content") or {}
    for media in ("application/json", "multipart/form-data", "application/x-www-form-urlencoded"):
        if media in content:
            return ts_type(content[media].get("schema"), indent)
    for media in content.values():
        return ts_type(media.get("schema"), indent)
    return None


# -------------------------------------------------------------------------------------------- the TypeScript module


def read(path: Path) -> dict[str, Any]:
    """The specification, with the code catalogue remembered for the type mapper."""
    global _CODE_ENUM
    spec = json.loads(path.read_text(encoding="utf-8"))
    _CODE_ENUM = tuple(spec.get("x-response-codes") or ())
    return spec


def typescript(spec: dict[str, Any]) -> str:
    schemas: dict[str, Any] = (spec.get("components") or {}).get("schemas") or {}
    codes: list[str] = sorted(spec.get("x-response-codes") or [])

    out = [HEADER]

    out.append("/**")
    out.append(" * Every code the backend can answer with. Branch on `code`, never on the message - and because this")
    out.append(" * union is closed, a code that does not exist is a compile error rather than a branch that never runs.")
    out.append(" */")
    out.append("export type ResponseCode =")
    out.extend(f"  | {json.dumps(code)}" for code in codes)
    out[-1] += ";"
    out.append("")

    out.append("/**")
    out.append(" * A success. `code` is always `\"SUCCESS\"`, the payload is in `data`, and `meta` carries the request id,")
    out.append(" * the timestamp and the status. Errors are `ErrorEnvelope` instead (docs/frontend/api-contract.md).")
    out.append(" */")
    out.append("export type ApiEnvelope<T> = {")
    out.append('  code: "SUCCESS";')
    out.append("  data: T;")
    out.append("  meta: ResponseMeta;")
    out.append("};\n")

    out.append("// " + "-" * 110)
    out.append("// Request and response shapes, one per Rust struct.")
    out.append("// " + "-" * 110 + "\n")

    for name in sorted(schemas, key=str.lower):
        schema = schemas[name]
        out.extend(_doc_lines(schema.get("description"), ""))
        out.append(f"export type {_safe_name(name)} = {ts_type(schema)};\n")

    out.append("// " + "-" * 110)
    out.append("// Every endpoint: its path, what it takes and what its `data` holds. `void` means no body.")
    out.append("// " + "-" * 110 + "\n")
    out.append("export type Endpoints = {")
    for entry in sorted(operations(spec), key=lambda e: e["id"]):
        operation, indent = entry["operation"], "    "
        out.extend(_doc_lines(operation.get("summary") or operation.get("description"), "  "))
        out.append(f"  {_quote_key(entry['id'])}: {{")
        out.append(f"    path: {json.dumps(entry['path'])};")
        out.append(f"    method: {json.dumps(entry['method'])};")
        if tags := operation.get("tags"):
            out.append(f"    tag: {json.dumps(tags[0])};")
        out.append(f"    auth: {json.dumps(bool(operation.get('security')))};")
        if params := _parameter_object(entry["parameters"], "path", indent):
            out.append(f"    params: {params};")
        if query := _parameter_object(entry["parameters"], "query", indent):
            out.append(f"    query: {query};")
        if body := _request_body(operation, indent):
            out.append(f"    body: {body};")
        payload, _ = response_body(operation)
        out.append(f"    response: {ts_type(payload, indent) if payload else 'void'};")
        out.append("  };")
    out.append("};\n")

    out.append("/** The operation ids of `Endpoints`. */")
    out.append("export type OperationId = keyof Endpoints;\n")
    out.append("/** What an operation answers with, unwrapped: `EndpointResponse<'read_users'>` is `UsersPublic`. */")
    out.append("export type EndpointResponse<K extends OperationId> = Endpoints[K]['response'];\n")
    out.append("/** What an operation's request body has to be, for the operations that take one. */")
    out.append("export type EndpointBody<K extends OperationId> = Endpoints[K] extends { body: infer B } ? B : never;")
    out.append("")

    return "\n".join(out)


# -------------------------------------------------------------------------------------------------- the endpoint doc


def _anchor(text: str) -> str:
    """GitHub-style heading anchor."""
    slug = re.sub(r"[^\w\s-]", "", text.lower()).strip()
    return re.sub(r"\s+", "-", slug)


def _short_type(schema: dict[str, Any] | None) -> str:
    """A type for the table: the ref name where there is one, an inline shape as `object`."""
    rendered = ts_type(schema)
    while "{" in rendered:
        rendered = re.sub(r"\{[^{}]*\}", "object", rendered)
    return f"`{' '.join(rendered.split())}`"


def endpoints_markdown(spec: dict[str, Any]) -> str:
    entries = operations(spec)
    by_tag: dict[str, list[dict[str, Any]]] = {}
    for entry in entries:
        tag = (entry["operation"].get("tags") or ["Other"])[0]
        by_tag.setdefault(tag, []).append(entry)

    codes: list[str] = sorted(spec.get("x-response-codes") or [])
    shared_set = set(spec.get("x-shared-response-codes") or [])
    shared = [c for c in codes if c in shared_set]
    business = [c for c in codes if c not in shared_set]

    out = [
        "# API endpoints",
        "",
        "Generated from the backend's OpenAPI document by `__ctrl__\\rust-native-ctrl.bat api types`. Do not edit by hand.",
        "",
        f"{len(entries)} endpoints, {len(by_tag)} groups. The response column is what lands in `data`; `—` is an answer",
        "with no body. **Auth** marks the endpoints that need a bearer token. Every path is relative to the API prefix",
        "(`/api/v1`). The local-only `/private/*` routes are not listed: they do not exist outside `ENVIRONMENT=local`.",
        "",
        "**Declared errors** are the business codes an endpoint names in its own route registration, for a client that",
        "has to branch. The list is documentation, not a guarantee of completeness: any endpoint can also answer with a",
        "status-derived code (`NOT_FOUND`, `VALIDATION_FAILED`, `FORBIDDEN`, ...), and the full catalogue is at the end",
        "of this page. An endpoint with no entry has no outcome worth branching on beyond those.",
        "",
        "The machine-readable version of this page is the specification itself, served at `/api/v1/openapi.json` where",
        "the docs are enabled. The TypeScript for every shape below is `frontend/src/lib/api/schema.ts`.",
        "",
        "## Groups",
        "",
    ]
    for tag in sorted(by_tag, key=str.lower):
        label = tag.replace("[", "\\[").replace("]", "\\]")
        out.append(f"- [{label}](#{_anchor(tag)}) - {len(by_tag[tag])} endpoints")
    out.append("")

    for tag in sorted(by_tag, key=str.lower):
        out.append(f"## {tag}")
        out.append("")
        out.append("| Method | Path | Operation | Auth | Response (`data`) | Declared errors |")
        out.append("|--------|------|-----------|------|-------------------|-----------------|")
        for entry in sorted(by_tag[tag], key=lambda e: (e["path"], e["method"])):
            operation = entry["operation"]
            payload, media = response_body(operation)
            response = _short_type(payload) if payload else "—"
            if payload and media and media != "application/json":
                response += f" ({media})"
            auth = "yes" if operation.get("security") else "—"
            raw = " *(not enveloped)*" if operation.get("x-raw-response") else ""
            declared = operation.get("x-error-codes") or []
            errors = "<br>".join(f"`{e['code']}` ({e['status']}) - {e['when']}" for e in declared) or "—"
            out.append(
                f"| `{entry['method']}` | `{entry['path']}` | `{entry['id']}` | {auth} | {response}{raw} | {errors} |"
            )
        out.append("")

    out.append("## Response codes")
    out.append("")
    out.append("Every value `code` can take. The status-derived ones are the fallback for a failure that has no business")
    out.append("code of its own; the module ones name an outcome a client may want to branch on. Neither list is a")
    out.append("message: the human-readable text is `meta.message`.")
    out.append("")
    out.append("### Shared")
    out.append("")
    for code in shared:
        out.append(f"- `{code}`")
    out.append("")
    out.append("### Per module")
    out.append("")
    for prefix, group in groupby(business, key=lambda code: code.split("_")[0]):
        out.append(f"**{prefix.title()}**")
        out.append("")
        out.extend(f"- `{code}`" for code in group)
        out.append("")
    return "\n".join(out) + "\n"


# ------------------------------------------------------------------------------------------------------------ write


def write_all(spec_path: Path, types_path: Path | None, doc_path: Path) -> tuple[int, int]:
    """Write both artefacts; returns (number of types, number of endpoints).

    A kit whose client is not TypeScript passes ``types_path=None`` and only gets the endpoint index.
    """
    spec = read(spec_path)
    doc_path.parent.mkdir(parents=True, exist_ok=True)
    if types_path is not None:
        types_path.parent.mkdir(parents=True, exist_ok=True)
        types_path.write_text(typescript(spec), encoding="utf-8", newline="\n")
    doc_path.write_text(endpoints_markdown(spec), encoding="utf-8", newline="\n")
    schemas = (spec.get("components") or {}).get("schemas") or {}
    return len(schemas), len(operations(spec))
