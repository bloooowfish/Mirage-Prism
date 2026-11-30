"""Enforce lint, expect, and unsafe safety ratchets against the baseline commit.

The repository is a Cargo workspace. Every member's Rust sources are scanned, files moved
out of the former single crate keep their grandfathered budget through LEGACY_LAYOUT_PREFIXES,
and workspace manifests are checked so lint inheritance, configuration discovery, core
dependency purity, and release feature isolation cannot silently regress.
"""

import bisect
import io
import re
import subprocess
import sys
import tarfile
import tomllib
from collections import Counter
from pathlib import Path


BASELINE = "881fe64"
BOUNDARY_BASELINE = "5f2125c"
ROOT = Path(__file__).resolve().parents[1]
GATED_EXPECT_LINTS = frozenset(
    {
        "too_many_lines",
        "too_many_arguments",
        "cognitive_complexity",
        "undocumented_unsafe_blocks",
    }
)
APP_MODS = frozenset(
    {
        "editor",
        "catalog",
        "db",
        "window",
        "ui",
        "settings",
        "keybinds",
        "i18n",
        "cli",
        "launch",
        "game_path",
        "logging",
        "debug_compare",
        "editor_overlay",
        "housing_assets",
        "housing_live",
        "housing_scene",
        "screenshot",
    }
)
FORBIDDEN_CORE_EXT = frozenset({"egui", "libsqlite3_sys", "mirage_prism"})
# Core-crate source roots. Paths inside are normalized to the historical `src/...` layout
# so the zone rules below apply unchanged to the extracted rendering core.
#
# Each core crate's `src/` maps onto the historical module of the former single crate:
# `lib.rs` is that module's `mod.rs`, `src/tests/` stays `src/tests/`, and a few crate-root
# files keep their own historical location.
CORE_CRATES = {
    "crates/ffxiv-assets/src/": ("ffxiv-assets", "assets"),
    "crates/ffxiv-scene/src/": ("ffxiv-scene", "scene"),
    "crates/ffxiv-renderer/src/": ("ffxiv-renderer", "renderer"),
}
CORE_CRATE_ROOT_FILES = {
    "crates/ffxiv-assets/src/diag.rs": "src/diag.rs",
    "crates/ffxiv-assets/src/test_fixtures.rs": "src/test_fixtures.rs",
}
CORE_PREFIXES = ("src/assets/", "src/scene/", "src/renderer/")
STRICT_ASSETS_PREFIXES = ("src/assets/chara/", "src/assets/anim/")
STRICT_ASSETS_FILES = frozenset({"src/assets/skeleton.rs"})
STRICT_SCENE_PREFIXES = ("src/scene/character/",)
STRICT_RENDERER_PREFIXES = ("src/renderer/character/",)
STRICT_RENDERER_FORBIDDEN_SUBMODS = frozenset({"live_edit", "editor_overlay"})
# Layered core crates: each may reference only lower layers (by crate name or alias path).
CORE_LAYERS = ("ffxiv-assets", "ffxiv-scene", "ffxiv-renderer")
CORE_CRATE_IDENT = {name: name.replace("-", "_") for name in CORE_LAYERS}
CORE_CRATE_MODULE = {"ffxiv-assets": "assets", "ffxiv-scene": "scene", "ffxiv-renderer": "renderer"}
NO_WINDOWS_CORE = frozenset({"ffxiv-assets", "ffxiv-scene"})
# Files moved out of the original crate keep the prior path's grandfathered budget, trying
# each historical layout in order (Milestone 1 workspace crate, then the original crate).
# Each prior path is claimed at most once, and never while it still exists in the tree.
LEGACY_LAYOUT_PREFIXES = ("crates/ffxiv-render-core/", "")

# Workspace manifest invariants.
CORE_PACKAGES = frozenset(CORE_LAYERS)
APP_LIB_PACKAGES = frozenset({"mirage-housing", "mirage-ui"})
WORKSPACE_LIB_PACKAGES = CORE_PACKAGES | APP_LIB_PACKAGES
APP_PACKAGE = "mirage-prism"
APP_LIB_FORBIDDEN_DEPS = {
    "mirage-housing": frozenset(
        {
            "windows",
            "egui",
            "ffxiv-renderer",
            "mirage-ui",
            APP_PACKAGE,
            "png",
            "tracing-subscriber",
            "windows-version",
        }
    ),
    "mirage-ui": frozenset(
        {
            "windows",
            "ffxiv-renderer",
            "libsqlite3-sys",
            APP_PACKAGE,
            "png",
            "tracing-subscriber",
            "windows-version",
        }
    ),
}
APP_LIB_SRC_FORBIDDEN = {
    "crates/mirage-housing/src/": frozenset({"windows", "egui", "ffxiv_renderer", "mirage_ui", "mirage_prism"}),
    "crates/mirage-ui/src/": frozenset({"windows", "ffxiv_renderer", "libsqlite3_sys", "mirage_prism"}),
}
APP_LIB_EXACT_LEGACY = {
    "crates/mirage-housing/src/icon_loader.rs": "src/ui/icon_loader.rs",
    "crates/mirage-housing/src/ui_prefs.rs": "src/ui/editor/ui_prefs.rs",
    "crates/mirage-ui/src/lib.rs": "src/ui/mod.rs",
}
CORE_FORBIDDEN_DEPS = frozenset(
    {
        "egui",
        "libsqlite3-sys",
        "mirage-housing",
        "mirage-ui",
        APP_PACKAGE,
        "png",
        "serde",
        "serde_json",
        "tracing-subscriber",
        "unicode-normalization",
        "windows-version",
    }
)
CORE_FORBIDDEN_WINDOWS_FEATURES = ("Win32_UI", "Win32_System_Diagnostics", "Win32_Storage_Xps")
RELEASE_ONLY_OFF_FEATURES = frozenset({"debug-compare", "test-hooks"})
MEMBER_LOCAL_CONFIGS = ("clippy.toml", ".clippy.toml", "rustfmt.toml", ".rustfmt.toml")
REQUIRED_WORKSPACE_LINTS = {
    "rust": {"unsafe_op_in_unsafe_fn": "warn", "unfulfilled_lint_expectations": "warn"},
    "clippy": {
        "too_many_arguments": "warn",
        "too_many_lines": "warn",
        "cognitive_complexity": "warn",
        "large_types_passed_by_value": "warn",
        "undocumented_unsafe_blocks": "warn",
        "dbg_macro": "deny",
        "todo": "warn",
        "unimplemented": "warn",
    },
}
LINT_LEVELS = {"allow": 0, "expect": 0, "warn": 1, "deny": 2, "forbid": 3}
CLIPPY_CONF_MAX = {
    "too-many-arguments-threshold": 7,
    "too-many-lines-threshold": 150,
    "cognitive-complexity-threshold": 30,
    "type-complexity-threshold": 250,
}


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT)


def snapshot(revision):
    # Archive the whole tree: older revisions predate `crates/`, and git archive rejects
    # pathspecs that match nothing. Only Rust sources are retained.
    archive = git("archive", "--format=tar", revision)
    with tarfile.open(fileobj=io.BytesIO(archive)) as files:
        return {
            entry.name: files.extractfile(entry).read().decode("utf-8")
            for entry in files
            if entry.isfile() and entry.name.endswith(".rs") and not entry.name.startswith("target/")
        }


def core_crate_of(path):
    """Return (package, historical module) for a core-crate source path, else None."""
    for prefix, info in CORE_CRATES.items():
        if path.startswith(prefix):
            return info
    return None


def core_relative(path):
    """Return the historical single-crate `src/...` path for a core-crate file, else None."""
    if path in CORE_CRATE_ROOT_FILES:
        return CORE_CRATE_ROOT_FILES[path]
    for prefix, (_, module) in CORE_CRATES.items():
        if path.startswith(prefix):
            rest = path[len(prefix):]
            if rest.startswith("tests/"):
                return "src/" + rest
            if rest == "lib.rs":
                return f"src/{module}/mod.rs"
            return f"src/{module}/{rest}"
    return None


def app_lib_legacy_candidates(path):
    """Return ordered legacy paths for files moved into `mirage-housing` or `mirage-ui`."""
    if path in APP_LIB_EXACT_LEGACY:
        return [APP_LIB_EXACT_LEGACY[path]]
    if path.startswith("crates/mirage-housing/src/"):
        rest = path[len("crates/mirage-housing/src/"):]
        if rest != "lib.rs":
            return ["src/" + rest]
    if path.startswith("crates/mirage-ui/src/"):
        rest = path[len("crates/mirage-ui/src/"):]
        if rest.startswith("tests/"):
            return ["src/" + rest]
        if rest != "lib.rs":
            return ["src/ui/" + rest]
    return []


def legacy_map(current_paths):
    """Map moved files to the unique prior paths whose ratchet budget they inherit."""
    claimed = set(current_paths)
    mapping = {}
    for path in sorted(current_paths):
        zone = core_relative(path)
        if zone is not None:
            raw_candidates = [layout + zone for layout in LEGACY_LAYOUT_PREFIXES]
        else:
            raw_candidates = app_lib_legacy_candidates(path)
        candidates = []
        for prior in raw_candidates:
            if prior != path and prior not in claimed:
                claimed.add(prior)
                candidates.append(prior)
        if candidates:
            mapping[path] = candidates
    return mapping


def prior_source(sources, path, legacy):
    """Return the reference text for `path`, following its legacy paths when it moved."""
    if path in sources:
        return sources[path]
    for old in legacy.get(path, ()):
        if old in sources:
            return sources[old]
    return ""


def formatted(text):
    config = ROOT / "rustfmt.toml"
    args = ["rustfmt", "--edition", "2024", "--emit", "stdout"]
    if config.exists():
        args += ["--config-path", str(config)]
    return subprocess.check_output(args, input=text.encode(), cwd=ROOT).decode("utf-8")


# Exclude comments and preserve literals as single tokens: HLSL and raw help text can
# contain Rust-looking braces, comments and keywords. Rust block comments can nest.
TOKEN = re.compile(
    r'''(?P<skip>\s+|//[^\n]*)|(?P<block>/\*)'''
    r'''|(?:br|cr|r)(?P<hash>\#*)".*?"(?P=hash)'''
    r'''|(?:b|c)?"(?:\\.|[^"\\])*"|b?'(?:\\(?:u\{[^}]+\}|x\w\w|.)|[^'\\\n])' '''
    r'''|[A-Za-z_]\w*|\d+|.''', re.DOTALL | re.VERBOSE,
)


def rust_tokens(text):
    text = text.replace("\r\n", "\n")
    words, lines = [], []
    newline_offsets = [m.start() for m in re.finditer("\n", text)]
    pos = 0
    while pos < len(text):
        match = TOKEN.match(text, pos)
        pos = match.end()
        if match.lastgroup == "block":
            depth = 1
            for marker in re.finditer(r"/\*|\*/", text[pos:]):
                depth += 1 if marker[0] == "/*" else -1
                if not depth:
                    pos += marker.end()
                    break
            else:
                raise ValueError("Unterminated block comment")
        elif match.lastgroup != "skip":
            words.append(match[0])
            lines.append(1 + bisect.bisect_left(newline_offsets, match.start()))
    return words, lines


def delimiters(words):
    stack, end = [], {}
    closing = {")": "(", "]": "[", "}": "{"}
    for i, token in enumerate(words):
        if token in ("(", "[", "{"):
            stack.append(i)
        elif token in closing:
            if not stack or words[stack[-1]] != closing[token]:
                raise ValueError(f"Unmatched delimiter at token {i}")
            end[stack.pop()] = i
    if stack:
        raise ValueError("Unclosed delimiter")
    return end


def preceding_comment(lines, line, safety=False):
    for index in range(line - 2, -1, -1):
        stripped = lines[index].strip()
        if not stripped or not stripped.startswith("//"):
            break
        if safety:
            if re.match(r"//\s*SAFETY:\s*\S", stripped):
                return True
        elif stripped.lstrip("/! ").strip():
            return True
    return False


def attribute_owner(words, end, after):
    while words[after:after + 2] == ["#", "["]:
        after = end[after + 1] + 1
    if words[after:after + 1] == ["pub"]:
        after += 1
        if words[after:after + 1] == ["("]:
            after = end[after] + 1
    while words[after:after + 1] in (["async"], ["unsafe"], ["extern"], ["default"]):
        after += 1
        if after < len(words) and words[after].startswith('"'):
            after += 1
    if words[after:after + 2] == ["const", "fn"]:
        after += 1
    return tuple(words[after:after + 2])


def source_rules(text):
    words, positions = rust_tokens(text)
    end = delimiters(words)
    lines = text.splitlines()
    findings = []
    function = ""
    brace_depth = 0
    for i, token in enumerate(words):
        if token == "{":
            brace_depth += 1
        elif token == "}":
            brace_depth -= 1
        if token == "fn" and i + 1 < len(words) and words[i + 1].isidentifier():
            function = words[i + 1]
        if token == "unsafe" and words[i + 1:i + 2] == ["{"]:
            if not preceding_comment(lines, positions[i], safety=True):
                body = tuple(words[i:end[i + 1] + 1])
                findings.append((("unsafe", function, body), positions[i]))
        if token != "#":
            continue
        inner = words[i + 1:i + 2] == ["!"]
        start = i + 1 + inner
        if words[start:start + 1] != ["["]:
            continue
        last = end[start]
        kinds = [j for j in range(start + 1, last) if words[j] in ("allow", "expect")
                 and words[j + 1] == "("]
        # Keep the item's identity through inserted sibling attributes and formatting.
        owner = attribute_owner(words, end, last + 1)
        for index in kinds:
            payload = words[index + 2:end[index + 1]]
            reason = any(
                payload[j:j + 2] == ["reason", "="] and len(payload[j + 2].strip('" ')) > 0
                for j in range(len(payload) - 2)
            )
            lint_names = payload[:payload.index("reason")] if "reason" in payload else payload
            if words[index] == "expect":
                if not reason:
                    findings.append((("expect without reason", owner, tuple(payload)), positions[i]))
                    continue
                gated = tuple(sorted({tok for tok in lint_names if tok in GATED_EXPECT_LINTS}))
                if gated:
                    findings.append((("complexity/safety expect", owner, gated), positions[i]))
                continue
            # The plan explicitly permits a justified, item-local dead_code allowance.
            if inner and brace_depth == 0 and "dead_code" in lint_names:
                findings.append((("inner allow(dead_code)", owner, tuple(payload)), positions[i]))
                continue
            if (not inner and [x for x in lint_names if x != ","] == ["dead_code"]
                    and (reason or preceding_comment(lines, positions[i]))):
                continue
            findings.append((("allow", owner, tuple(words[i:last + 1])), positions[i]))
    return findings


def rule_excess(current, prior):
    budget = Counter(key for key, _ in prior)
    excess = []
    for key, line in current:
        if budget[key] > 0:
            budget[key] -= 1
        else:
            excess.append((key, line))
    return excess


def audit_file(path, text, references, legacy=None, crate_roots=frozenset({"src/main.rs", "src/lib.rs"})):
    errors = []
    rules = None
    reported = set()
    for revision, sources in references:
        prior = prior_source(sources, path, legacy or {})
        if text == prior:
            continue
        if rules is None:
            rules = source_rules(text)
        excess = rule_excess(rules, source_rules(prior))
        if excess and prior:
            # rustfmt may add trailing commas or reorder use items. Compare against
            # its exact output as well, so formatting alone never creates a new block.
            prior_fmt = formatted(prior)
            still_new = set(rule_excess(rules, source_rules(prior_fmt)))
            excess = [item for item in excess if item in still_new]
        for (kind, _, _), line in excess:
            if (kind, line) not in reported:
                detail = " requires an adjacent // SAFETY: explanation" if kind == "unsafe" else ""
                errors.append(f"line {line}: new or modified {kind}{detail} (vs {revision})")
                reported.add((kind, line))
    if path in crate_roots:
        root_rules = source_rules(text) if rules is None else rules
        for (kind, _, _), line in root_rules:
            if kind == "inner allow(dead_code)" and (kind, line) not in reported:
                errors.append(f"line {line}: crate-wide allow(dead_code) is prohibited")
    return errors


def _is_cfg_test_attr(attr_tokens):
    if len(attr_tokens) < 4 or attr_tokens[0] != "cfg" or attr_tokens[1] != "(":
        return False
    inner = attr_tokens[2:-1]
    for i, tok in enumerate(inner):
        if tok == "test":
            if i >= 2 and inner[i - 2:i] == ["not", "("]:
                continue
            return True
    return False


def cfg_test_token_mask(words, end):
    """Return token indices that belong to #[cfg(test)] items."""
    masked = set()
    n = len(words)
    i = 0
    while i < n:
        if words[i:i + 2] == ["#", "["] and i + 1 in end:
            attr_end = end[i + 1]
            if _is_cfg_test_attr(words[i + 2:attr_end]):
                j = attr_end + 1
                while j + 1 < n and words[j:j + 2] == ["#", "["] and j + 1 in end:
                    j = end[j + 1] + 1
                k = j
                while k < n:
                    if words[k] == "{" and k in end:
                        item_end = end[k]
                        masked.update(range(i, item_end + 1))
                        i = item_end + 1
                        break
                    if words[k] == ";":
                        masked.update(range(i, k + 1))
                        i = k + 1
                        break
                    k += 1
                else:
                    i = attr_end + 1
                continue
            i = attr_end + 1
            continue
        i += 1
    return masked


def _expand_use_tree(words, start, limit, prefix=()):
    results = []
    i = start
    cur = list(prefix)
    while i < limit:
        tok = words[i]
        if tok == "{":
            depth = 1
            j = i + 1
            while j < limit and depth > 0:
                if words[j] == "{":
                    depth += 1
                elif words[j] == "}":
                    depth -= 1
                j += 1
            results.extend(_expand_use_tree(words, i + 1, j - 1, tuple(cur)))
            i = j
            if i < limit and words[i] == ",":
                i += 1
            cur = list(prefix)
        elif tok == ",":
            if cur and cur != list(prefix):
                results.append((tuple(cur), i - 1))
            cur = list(prefix)
            i += 1
        elif tok == "as":
            if cur:
                results.append((tuple(cur), i - 1))
            i += 2
            cur = list(prefix)
            if i < limit and words[i] == ",":
                i += 1
        elif tok == ":":
            i += 2 if i + 1 < limit and words[i + 1] == ":" else 1
        elif tok == "self":
            if cur:
                results.append((tuple(cur), i))
            i += 1
            if i < limit and words[i] == "as":
                i += 2
            cur = list(prefix)
        else:
            cur.append(tok)
            i += 1
    if cur and cur != list(prefix):
        results.append((tuple(cur), limit - 1))
    return results


def _collect_prod_paths(words, positions, end):
    """Extract all production (non-#[cfg(test)]) use-trees and inline module paths."""
    masked = cfg_test_token_mask(words, end)
    use_tokens = set()
    paths = []
    n = len(words)
    i = 0
    while i < n:
        if i in masked:
            i += 1
            continue
        if words[i] == "use" and (i == 0 or words[i - 1] != "#"):
            j = i + 1
            while j < n and words[j] != ";":
                j += 1
            if j < n:
                use_tokens.update(range(i, j + 1))
                for segs, tok_idx in _expand_use_tree(words, i + 1, j):
                    if segs:
                        paths.append((segs, positions[tok_idx]))
                i = j + 1
                continue
        if words[i:i + 2] == ["extern", "crate"] and i + 2 < n and words[i + 2].isidentifier():
            paths.append(((words[i + 2],), positions[i + 2]))
            i += 3
            continue
        i += 1

    i = 0
    while i < n:
        if i in masked or i in use_tokens:
            i += 1
            continue
        tok = words[i]
        if (
            (
                tok in ("crate", "super", "egui", "libsqlite3_sys", "windows", "mirage_prism")
                or tok in CORE_CRATE_IDENT.values()
            )
            and i + 3 < n
            and words[i + 1:i + 3] == [":", ":"]
            and (i == 0 or words[i - 1] not in (":", "."))
        ):
            segs = [tok]
            k = i + 1
            while k + 2 < n and words[k:k + 2] == [":", ":"] and words[k + 2].isidentifier():
                segs.append(words[k + 2])
                k += 3
            if len(segs) >= 2:
                paths.append((tuple(segs), positions[i]))
            i = k
            continue
        i += 1
    return paths


def _strict_zone(path):
    if path in STRICT_ASSETS_FILES or path.startswith(STRICT_ASSETS_PREFIXES):
        return "strict-assets"
    if path.startswith(STRICT_SCENE_PREFIXES):
        return "strict-scene"
    if path.startswith(STRICT_RENDERER_PREFIXES):
        return "strict-renderer"
    return None


def _is_test_only_file(path):
    return (
        path.endswith("/tests.rs")
        or path.endswith("_tests.rs")
        or path.startswith("src/tests/")
        or "/tests/" in path
    )


def boundary_findings(path, text, core_crate=None):
    """Return (hard_violations, ratcheted_couplings) for rendering-core production files.

    `path` is the historical single-crate path (`src/...`). Inside an extracted core crate
    every non-test file is core; the historical `src/{assets,scene,renderer}` prefixes still
    select the zones, and the crate layering (`assets -> scene -> renderer`) is enforced.
    """
    if not (core_crate or path.startswith(CORE_PREFIXES)) or _is_test_only_file(path):
        return [], []
    words, positions = rust_tokens(text)
    end = delimiters(words)
    paths = _collect_prod_paths(words, positions, end)
    zone = _strict_zone(path)
    hard = []
    ratcheted = []
    higher_crates, higher_mods = set(), set()
    if core_crate in CORE_LAYERS:
        above = CORE_LAYERS[CORE_LAYERS.index(core_crate) + 1:]
        higher_crates = {CORE_CRATE_IDENT[name] for name in above}
        higher_mods = {CORE_CRATE_MODULE[name] for name in above}

    for segs, line in paths:
        root = segs[0]
        if root in FORBIDDEN_CORE_EXT:
            hard.append((f"forbidden core dependency `{root}`", line))
            continue
        if root in higher_crates:
            hard.append((f"core layer violation `{root}` in {core_crate}", line))
            continue
        if root == "crate" and len(segs) >= 2 and segs[1] in higher_mods:
            hard.append((f"core layer violation `crate::{segs[1]}` in {core_crate}", line))
            continue
        if root == "windows" and core_crate in NO_WINDOWS_CORE:
            hard.append((f"`windows` in CPU-only core crate {core_crate}", line))
            continue

        if zone == "strict-assets":
            if root == "crate" and len(segs) >= 2 and segs[1] in (APP_MODS | {"scene", "renderer"}):
                hard.append((f"strict-assets boundary violation `crate::{segs[1]}`", line))
            elif root == "windows":
                hard.append(("strict-assets boundary violation `windows`", line))
            continue

        if zone == "strict-scene":
            if root == "crate" and len(segs) >= 2 and segs[1] in (APP_MODS | {"renderer"}):
                hard.append((f"strict-scene boundary violation `crate::{segs[1]}`", line))
            elif root == "windows":
                hard.append(("strict-scene boundary violation `windows`", line))
            continue

        if zone == "strict-renderer":
            if root == "crate" and len(segs) >= 2 and segs[1] in APP_MODS:
                hard.append((f"strict-renderer boundary violation `crate::{segs[1]}`", line))
            elif (
                root == "crate"
                and len(segs) >= 3
                and segs[1] == "renderer"
                and segs[2] in STRICT_RENDERER_FORBIDDEN_SUBMODS
            ):
                hard.append((f"strict-renderer boundary violation `crate::renderer::{segs[2]}`", line))
            elif root == "super" and len(segs) >= 2 and segs[1] in STRICT_RENDERER_FORBIDDEN_SUBMODS:
                hard.append((f"strict-renderer boundary violation `super::{segs[1]}`", line))
            elif segs[:3] == ("windows", "Win32", "UI"):
                hard.append(("strict-renderer boundary violation `windows::Win32::UI`", line))
            continue

        # Legacy core files under src/{assets,scene,renderer}/**: ratchet existing coupling.
        if root == "crate" and len(segs) >= 2:
            second = segs[1]
            if second in APP_MODS:
                ratcheted.append((("boundary", f"crate::{second}"), line))
            elif path.startswith("src/assets/") and second in ("scene", "renderer"):
                ratcheted.append((("boundary", f"crate::{second}"), line))
            elif path.startswith("src/scene/") and second == "renderer":
                ratcheted.append((("boundary", "crate::renderer"), line))
        elif segs[:3] == ("windows", "Win32", "UI"):
            ratcheted.append((("boundary", "windows::Win32::UI"), line))

    return hard, ratcheted


def audit_boundary(path, text, boundary_refs, legacy=None):
    for prefix, forbidden in APP_LIB_SRC_FORBIDDEN.items():
        if path.startswith(prefix) and not _is_test_only_file(path):
            words, positions = rust_tokens(text)
            end = delimiters(words)
            return [
                f"line {line}: forbidden `{segs[0]}` dependency in `{prefix.split('/')[1]}`"
                for segs, line in _collect_prod_paths(words, positions, end)
                if segs[0] in forbidden
            ]
    rel = core_relative(path)
    crate_info = core_crate_of(path)
    core_crate = crate_info[0] if crate_info else None
    zone_path = rel if rel is not None else path
    hard, ratcheted = boundary_findings(zone_path, text, core_crate)
    errors = [f"line {line}: {msg}" for msg, line in hard]
    if not ratcheted:
        return errors
    reported = set()
    for revision, sources in boundary_refs:
        prior = prior_source(sources, path, legacy or {})
        if text == prior:
            continue
        _, prior_ratcheted = boundary_findings(zone_path, prior, core_crate) if prior else ([], [])
        for (_, target), line in rule_excess(ratcheted, prior_ratcheted):
            if (target, line) not in reported:
                errors.append(
                    f"line {line}: new core boundary coupling to `{target}` (vs {revision})"
                )
                reported.add((target, line))
    return errors


def load_toml(path):
    with open(path, "rb") as handle:
        return tomllib.load(handle)


def workspace_members(manifest):
    """Resolve `[workspace].members` (literal paths or trailing `/*` globs) to directories."""
    members = []
    for entry in manifest.get("workspace", {}).get("members", ["."]):
        if entry.endswith("/*"):
            base = ROOT / entry[:-2]
            members.extend(sorted(p for p in base.iterdir() if (p / "Cargo.toml").is_file()))
        else:
            members.append((ROOT / entry).resolve())
    return members


def crate_root_files(member_dir, manifest):
    """Crate root sources (lib/bin) of one member, as repository-relative POSIX paths."""
    roots = set()
    lib = manifest.get("lib", {})
    candidates = [member_dir / lib.get("path", "src/lib.rs"), member_dir / "src/main.rs"]
    candidates += [member_dir / b["path"] for b in manifest.get("bin", []) if "path" in b]
    bin_dir = member_dir / "src/bin"
    if bin_dir.is_dir():
        candidates += sorted(bin_dir.glob("*.rs")) + sorted(bin_dir.glob("*/main.rs"))
    for candidate in candidates:
        if candidate.is_file():
            roots.add(candidate.resolve().relative_to(ROOT).as_posix())
    return roots


def _dependency_tables(manifest):
    tables = [manifest.get(k, {}) for k in ("dependencies", "dev-dependencies", "build-dependencies")]
    for target in manifest.get("target", {}).values():
        tables += [target.get(k, {}) for k in ("dependencies", "dev-dependencies", "build-dependencies")]
    return tables


def _dependency_features(spec, workspace_deps, name):
    features = []
    if isinstance(spec, dict):
        features += spec.get("features", [])
        if spec.get("workspace"):
            inherited = workspace_deps.get(name, {})
            if isinstance(inherited, dict):
                features += inherited.get("features", [])
    return features


def audit_manifests():
    """Check workspace-level invariants that keep every ratchet active in every member."""
    errors = []
    root_manifest = load_toml(ROOT / "Cargo.toml")
    workspace = root_manifest.get("workspace")
    if workspace is None:
        return ["Cargo.toml: missing [workspace]"], set(), [ROOT]
    workspace_deps = workspace.get("dependencies", {})
    lints = workspace.get("lints", {})
    for tool, required in REQUIRED_WORKSPACE_LINTS.items():
        for lint, level in required.items():
            have = lints.get(tool, {}).get(lint)
            have = have.get("level") if isinstance(have, dict) else have
            if LINT_LEVELS.get(have, -1) < LINT_LEVELS[level]:
                errors.append(f"Cargo.toml: [workspace.lints.{tool}] {lint} must be at least {level!r}")

    clippy_conf = load_toml(ROOT / "clippy.toml")
    for key, limit in CLIPPY_CONF_MAX.items():
        if clippy_conf.get(key, limit + 1) > limit:
            errors.append(f"clippy.toml: {key} must be <= {limit}")
    if clippy_conf.get("avoid-breaking-exported-api", True) is not False:
        errors.append("clippy.toml: avoid-breaking-exported-api must be false for library members")

    members = workspace_members(root_manifest)
    crate_roots = set()
    for member in members:
        rel = member.relative_to(ROOT).as_posix() if member != ROOT else "."
        manifest_path = member / "Cargo.toml"
        if not manifest_path.is_file():
            errors.append(f"{rel}: workspace member without Cargo.toml")
            continue
        manifest = load_toml(manifest_path)
        package = manifest.get("package", {})
        name = package.get("name", rel)
        where = f"{rel}/Cargo.toml"
        crate_roots |= crate_root_files(member, manifest)
        if manifest.get("lints", {}).get("workspace") is not True:
            errors.append(f"{where}: [lints] workspace = true is required")
        if member != ROOT:
            for config in MEMBER_LOCAL_CONFIGS:
                if (member / config).exists():
                    errors.append(f"{rel}/{config}: member-local config shadows the workspace root")
        default_features = set(manifest.get("features", {}).get("default", []))
        for feature in sorted(default_features & RELEASE_ONLY_OFF_FEATURES):
            errors.append(f"{where}: `{feature}` must not be a default feature")
        for dep_name, spec in manifest.get("dependencies", {}).items():
            for feature in _dependency_features(spec, workspace_deps, dep_name):
                if feature in RELEASE_ONLY_OFF_FEATURES:
                    errors.append(f"{where}: [dependencies] {dep_name} enables `{feature}`")
        if name in WORKSPACE_LIB_PACKAGES:
            crate_types = set(manifest.get("lib", {}).get("crate-type", ["rlib"]))
            if not crate_types <= {"rlib", "lib"}:
                errors.append(f"{where}: workspace library must stay a static rlib")
            if "build" in package or (member / "build.rs").exists():
                errors.append(f"{where}: workspace library crate must not have a build script")
        if name in APP_LIB_FORBIDDEN_DEPS:
            forbidden = APP_LIB_FORBIDDEN_DEPS[name]
            for table in _dependency_tables(manifest):
                for dep_name in table:
                    if dep_name in forbidden:
                        errors.append(f"{where}: forbidden dependency `{dep_name}` in `{name}`")
        if name in CORE_PACKAGES:
            allowed_core = set(CORE_LAYERS[:CORE_LAYERS.index(name)]) if name in CORE_LAYERS else set()
            for table in _dependency_tables(manifest):
                for dep_name, spec in table.items():
                    if dep_name in CORE_FORBIDDEN_DEPS:
                        errors.append(f"{where}: forbidden core dependency `{dep_name}`")
                    if dep_name in CORE_PACKAGES and dep_name not in allowed_core:
                        errors.append(f"{where}: core layer violation, `{name}` must not depend on `{dep_name}`")
                    if dep_name == "windows":
                        if name in NO_WINDOWS_CORE:
                            errors.append(f"{where}: CPU-only core crate must not depend on `windows`")
                        for feature in _dependency_features(spec, workspace_deps, dep_name):
                            if feature.startswith(CORE_FORBIDDEN_WINDOWS_FEATURES):
                                errors.append(f"{where}: forbidden core windows feature `{feature}`")
    return errors, crate_roots, members


def source_paths(members):
    """All tracked or unignored Rust sources inside workspace members."""
    listed = git("ls-files", "-z", "--cached", "--others", "--exclude-standard")
    member_prefixes = sorted(
        {"" if m == ROOT else m.relative_to(ROOT).as_posix() + "/" for m in members}
    )
    paths = set()
    for path in listed.decode().split("\0"):
        if path.endswith(".rs") and not path.startswith("target/"):
            if any(path.startswith(prefix) for prefix in member_prefixes):
                paths.add(path)
    return sorted(paths)


def main():
    manifest_errors, crate_roots, members = audit_manifests()

    snapshots = {BASELINE: snapshot(BASELINE)}
    references = [(BASELINE, snapshots[BASELINE])]
    head_sha = git("rev-parse", "HEAD")
    baseline_sha = git("rev-parse", BASELINE)
    if head_sha != baseline_sha:
        snapshots["HEAD"] = snapshot("HEAD")
        references.append(("HEAD", snapshots["HEAD"]))
        references.append(("HEAD^", snapshot("HEAD^")))

    boundary_sha = git("rev-parse", BOUNDARY_BASELINE)
    if boundary_sha == head_sha and "HEAD" in snapshots:
        boundary_snap = snapshots["HEAD"]
    else:
        boundary_snap = snapshot(BOUNDARY_BASELINE)
    boundary_refs = [(BOUNDARY_BASELINE, boundary_snap)]
    if head_sha != boundary_sha:
        head_snap = snapshots.get("HEAD") or snapshot("HEAD")
        boundary_refs.append(("HEAD", head_snap))

    paths = [p for p in source_paths(members) if (ROOT / p).is_file()]
    legacy = legacy_map(paths)
    checked, errors = 0, list(manifest_errors)
    for path in paths:
        checked += 1
        text = (ROOT / path).read_text(encoding="utf-8")
        for issue in audit_file(path, text, references, legacy, crate_roots):
            errors.append(f"{path}: {issue}")
        for issue in audit_boundary(path, text, boundary_refs, legacy):
            errors.append(f"{path}: {issue}")
    for error in errors:
        print(error)
    print(
        f"Rust guardrails: {checked} files in {len(members)} workspace members "
        f"({len(legacy)} legacy-mapped); {len(errors)} violations "
        f"(baseline {BASELINE}, boundary {BOUNDARY_BASELINE})"
    )
    return bool(errors)


if __name__ == "__main__":
    sys.exit(main())
