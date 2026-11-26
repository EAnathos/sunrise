#!/usr/bin/env python3
"""Mechanically move every attachment codec to the context-taking shape (#5085).

Before: `encode: fn(&T) -> Result<Compound, AttachmentError>` and
        `decode: fn(&Compound) -> Result<T, AttachmentError>`.
After:  `encode: fn(&T, &EncodeContext) -> Result<Option<Compound>, AttachmentError>` and
        `decode: fn(&Compound, &DecodeContext) -> Result<T, AttachmentError>`.

For each `AttachmentCodec { encode, decode }` literal the script
  * adds a context parameter to a closure, or to the `fn` the field names in the same file,
  * wraps an encoder's final `Ok(x)` as `Ok(Some(x))` (any other final expression is
    written `(expr).map(Some)`; a final `Err(..)` or panic is left alone),
  * adds `&EncodeContext::empty()` / `&DecodeContext::empty()` to direct calls of those `fn`s,
  * imports the context types where the file imports `AttachmentCodec` by name,
and rewrites `.try_to_nbt().unwrap()` to `.to_nbt(&"test")` (the save now logs and skips a
failing key instead of returning an error).

Anything it cannot place it prints as `WARN path:line` for a hand commit. Run from the repo root:

    python3 tools/migrate_attachment_codecs.py [--check]
"""

from __future__ import annotations

import argparse
import pathlib
import re
import sys

WARNINGS: list[str] = []


def skip_literal(text: str, i: int) -> int:
    """If a string, char literal or comment starts at `i`, return the index after it, else `i`."""
    n = len(text)
    ch = text[i]
    if text.startswith("//", i):
        end = text.find("\n", i)
        return n if end < 0 else end
    if text.startswith("/*", i):
        end = text.find("*/", i + 2)
        return n if end < 0 else end + 2
    if ch == '"':
        j = i + 1
        while j < n:
            if text[j] == "\\":
                j += 2
            elif text[j] == '"':
                return j + 1
            else:
                j += 1
        return n
    if ch == "r" and re.match(r'r#*"', text[i:i + 8]) and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
        m = re.match(r'r(#*)"', text[i:])
        close = '"' + m.group(1)
        end = text.find(close, i + len(m.group(0)))
        return n if end < 0 else end + len(close)
    if ch == "'":
        m = re.match(r"'(\\.[^']*|[^\\'])'", text[i:])
        if m:
            return i + len(m.group(0))
    return i


def match_close(text: str, open_index: int) -> int:
    """Index of the bracket closing the one at `open_index`."""
    pairs = {"(": ")", "[": "]", "{": "}"}
    stack = [pairs[text[open_index]]]
    i = open_index + 1
    n = len(text)
    while i < n:
        j = skip_literal(text, i)
        if j != i:
            i = j
            continue
        ch = text[i]
        if ch in pairs:
            stack.append(pairs[ch])
        elif ch in ")]}":
            if not stack or ch != stack[-1]:
                raise ValueError(f"unbalanced {ch!r} at {i}")
            stack.pop()
            if not stack:
                return i
        i += 1
    raise ValueError(f"unclosed bracket at {open_index}")


def depth0(text: str, start: int, end: int):
    """Yield (index, char) of the characters of text[start:end] outside any bracket or literal."""
    depth = 0
    i = start
    while i < end:
        j = skip_literal(text, i)
        if j != i:
            i = j
            continue
        ch = text[i]
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth -= 1
        elif depth == 0:
            yield i, ch
        i += 1


def split_fields(text: str, start: int, end: int) -> list[tuple[int, int]]:
    """Spans of the top-level comma-separated items in text[start:end]."""
    spans = []
    cur = start
    for i, ch in depth0(text, start, end):
        if ch == ",":
            spans.append((cur, i))
            cur = i + 1
    if text[cur:end].strip():
        spans.append((cur, end))
    return spans


def line_of(text: str, index: int) -> int:
    return text.count("\n", 0, index) + 1


NEVER = re.compile(r"^(?:std::)?(?:panic|unreachable|todo|unimplemented)(?:::\w+)?!?\s*[(\[{]")


def wrap_expr(expr: str) -> str:
    """Rewrite an encoder result expression to produce `Result<Option<Compound>, _>`."""
    stripped = expr.strip()
    lead = expr[: len(expr) - len(expr.lstrip())]
    trail = expr[len(expr.rstrip()):]
    if NEVER.match(stripped):
        return expr
    if stripped.startswith("Err(") and match_close(stripped, 3) == len(stripped) - 1:
        return expr
    if stripped.startswith("Ok(") and match_close(stripped, 2) == len(stripped) - 1:
        return f"{lead}Ok(Some({stripped[3:-1]})){trail}"
    return f"{lead}({stripped}).map(Some){trail}"


def wrap_block(block: str, where: str) -> str:
    """Rewrite the tail of a `{ ... }` block (or of an expression) for an encoder."""
    stripped = block.strip()
    if not (stripped.startswith("{") and match_close(stripped, 0) == len(stripped) - 1):
        return wrap_expr(block)
    lead = block[: len(block) - len(block.lstrip())]
    trail = block[len(block.rstrip()):]
    inner_start, inner_end = 1, len(stripped) - 1
    inner = stripped
    # Last depth-0 `Ok(` that starts a statement and runs to the end of the block.
    best = None
    for i, _ in depth0(inner, inner_start, inner_end):
        if inner.startswith("Ok(", i) and re.search(r"(^|[;{}])\s*$", inner[inner_start:i]):
            close = match_close(inner, i + 2)
            if inner[close + 1:inner_end].strip() == "":
                best = (i, close)
    if best:
        i, close = best
        out = inner[: i + 3] + "Some(" + inner[i + 3:close] + ")" + inner[close:]
        return f"{lead}{out}{trail}"
    # Otherwise the tail is whatever follows the last depth-0 `;` or block statement.
    last_stmt_end = inner_start
    for i, ch in depth0(inner, inner_start, inner_end):
        if ch == ";":
            last_stmt_end = i + 1
    tail = inner[last_stmt_end:inner_end]
    if not tail.strip():
        WARNINGS.append(f"WARN {where}: encoder block has no tail expression")
        return block
    # A tail that follows block statements (`if .. {}` with no `;`) starts at its own line.
    lines = tail.split("\n")
    if len(lines) > 1 and not tail.lstrip().startswith(("Ok(", "Err(")):
        WARNINGS.append(f"WARN {where}: encoder tail needs a look: {tail.strip()[:60]!r}")
    wrapped = wrap_expr(tail)
    return f"{lead}{inner[:last_stmt_end]}{wrapped}{inner[inner_end:]}{trail}"


def closure_parts(expr: str):
    """Split a closure into (head, params, body) or None."""
    m = re.match(r"\s*(move\s+)?\|", expr)
    if not m:
        return None
    open_bar = m.end() - 1
    i = open_bar + 1
    depth = 0
    while i < len(expr):
        ch = expr[i]
        if ch in "<([{":
            depth += 1
        elif ch in ">)]}":
            depth -= 1
        elif ch == "|" and depth == 0:
            break
        i += 1
    return expr[:open_bar], expr[open_bar + 1:i], expr[i + 1:]


def migrate_closure(expr: str, role: str, where: str) -> str:
    head, params, body = closure_parts(expr)
    new_params = add_param_untyped(params)
    if role == "encode":
        body = wrap_block(body, where)
    return f"{head}|{new_params}|{body}"


def add_param_untyped(params: str) -> str:
    base = params.rstrip()
    tail = params[len(base):]
    if not base.strip():
        return "_"
    if base.endswith(","):
        return f"{base} _{tail}"
    return f"{base}, _{tail}"


CODEC_LITERAL = re.compile(r"(?<!struct )(?<![\w])((?:\w+::)*)AttachmentCodec\s*\{")
FIELD = re.compile(r"^\s*(encode|decode)\s*(?::\s*(.*))?$", re.S)


def find_literals(text: str):
    for m in CODEC_LITERAL.finditer(text):
        before = text[max(0, m.start() - 12):m.start()]
        if re.search(r"struct\s*$", before) or re.search(r"impl[^{]*$", text[max(0, m.start() - 40):m.start()]):
            continue
        open_brace = m.end() - 1
        yield m, open_brace, match_close(text, open_brace)


def qualified_context(text: str, role: str) -> str:
    name = "EncodeContext" if role == "encode" else "DecodeContext"
    if re.search(r"\buse\b[^;]*\bAttachmentCodec\b", text, re.S) or "use super::*" in text:
        return name
    m = re.search(r"((?:\w+::)+)AttachmentCodec", text)
    if m:
        return m.group(1) + name
    return name


def migrate_text(path: pathlib.Path, text: str) -> tuple[str, int]:
    changed = 0
    fn_roles: dict[str, str] = {}
    edits: list[tuple[int, int, str]] = []
    for m, open_brace, close_brace in find_literals(text):
        for s, e in split_fields(text, open_brace + 1, close_brace):
            raw = text[s:e]
            fm = FIELD.match(raw)
            if not fm:
                continue
            role, value = fm.group(1), fm.group(2)
            where = f"{path}:{line_of(text, s)}"
            if value is None:
                fn_roles[role] = role
                continue
            v = value.strip()
            if v.startswith("|") or v.startswith("move |"):
                lead = raw[: raw.index(value)] if value in raw else ""
                edits.append((s + len(raw) - len(value), e, migrate_closure(value, role, where)))
                changed += 1
            elif re.fullmatch(r"[\w:]+", v):
                fn_roles[v.split("::")[-1]] = role
            else:
                WARN = f"WARN {where}: {role} is not a closure or a path: {v[:50]!r}"
                WARNINGS.append(WARN)
    for s, e, new in sorted(edits, reverse=True):
        text = text[:s] + new + text[e:]
    if not fn_roles:
        return text, changed
    needed: set[str] = set()
    # Function definitions named by a field of a literal in this file.
    for name, role in fn_roles.items():
        for fm in re.finditer(rf"\bfn\s+{re.escape(name)}\s*(<[^>]*>)?\s*\(", text):
            open_paren = fm.end() - 1
            close_paren = match_close(text, open_paren)
            where = f"{path}:{line_of(text, fm.start())}"
            ctx = qualified_context(text, role)
            params = text[open_paren + 1:close_paren]
            sep = ", " if params.strip() and not params.rstrip().endswith(",") else (" " if params.strip() else "")
            new_params = f"{params.rstrip()}{sep}_: &{ctx}" if params.strip() else f"_: &{ctx}"
            # Return type and body.
            brace = text.find("{", close_paren)
            signature_tail = text[close_paren + 1:brace]
            if role == "encode":
                signature_tail = re.sub(r"Result<\s*((?:\w+::)*)Compound\s*,", r"Result<Option<\1Compound>,", signature_tail, count=1)
            body_end = match_close(text, brace)
            body = text[brace:body_end + 1]
            if role == "encode":
                body = wrap_block(body, where)
            text = text[:open_paren + 1] + new_params + ")" + signature_tail + body + text[body_end + 1:]
            changed += 1
            needed.add(role)
    # Direct calls of those functions.
    for name, role in fn_roles.items():
        ctx = ("EncodeContext" if role == "encode" else "DecodeContext")
        pos = 0
        pattern = re.compile(rf"(?<![\w.:]){re.escape(name)}\s*\(")
        while True:
            cm = pattern.search(text, pos)
            if not cm:
                break
            if re.search(r"\bfn\s+$", text[max(0, cm.start() - 6):cm.start()]):
                pos = cm.end()
                continue
            open_paren = cm.end() - 1
            close_paren = match_close(text, open_paren)
            args = text[open_paren + 1:close_paren]
            if "_: &" in args:
                pos = cm.end()
                continue
            sep = ", " if args.strip() and not args.rstrip().endswith(",") else ""
            new_args = f"{args.rstrip()}{sep}&{ctx}::empty()" if args.strip() else f"&{ctx}::empty()"
            text = text[:open_paren + 1] + new_args + text[close_paren:]
            needed.add(role)
            changed += 1
            pos = open_paren + 1 + len(new_args)
    # Imports: only where the file imports `AttachmentCodec` by name.
    names = sorted({"EncodeContext" if r == "encode" else "DecodeContext" for r in needed})
    names = [n for n in names if not re.search(rf"\buse\b[^;]*\b{n}\b", text, re.S)]
    if names and "use super::*" not in text:
        um = re.search(r"use\s+([\w:]+)::\{([^}]*\bAttachmentCodec\b[^}]*)\}", text, re.S)
        sm = re.search(r"use\s+([\w:]+)::AttachmentCodec;", text)
        if um:
            inner = um.group(2)
            new_inner = inner.replace("AttachmentCodec", "AttachmentCodec, " + ", ".join(names), 1)
            text = text[:um.start(2)] + new_inner + text[um.end(2):]
        elif sm:
            text = text[:sm.start()] + f"use {sm.group(1)}::{{AttachmentCodec, {', '.join(names)}}};" + text[sm.end():]
        elif "AttachmentCodec" in text and not re.search(r"\w+::AttachmentCodec", text):
            WARNINGS.append(f"WARN {path}: needs an import of {names}")
    return text, changed


def migrate_to_nbt(text: str) -> tuple[str, int]:
    return re.subn(r"\.try_to_nbt\(\)\s*\.unwrap\(\)", '.to_nbt(&"test")', text)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Report files without editing them")
    args = parser.parse_args()
    root = pathlib.Path(".")
    paths = sorted(
        list(root.glob("crates/**/*.rs"))
        + list(root.glob("docs/modding/**/*.rs"))
        + list(root.glob("docs/modding/**/*.md"))
    )
    files = 0
    sites = 0
    for path in paths:
        original = path.read_text(encoding="utf-8")
        if "AttachmentCodec" not in original and "try_to_nbt" not in original:
            continue
        text, count = migrate_text(path, original)
        text, nbt = migrate_to_nbt(text)
        count += nbt
        if text != original:
            files += 1
            sites += count
            if not args.check:
                path.write_text(text, encoding="utf-8")
            print(f"{path}: {count}")
    for warning in WARNINGS:
        print(warning)
    print(f"Total: {sites} sites in {files} files")
    return 0


if __name__ == "__main__":
    sys.exit(main())
