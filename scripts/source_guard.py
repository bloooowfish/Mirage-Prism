"""Check Rust file growth and lint/safety changes against the original source."""

import bisect
import io
import re
import subprocess
import sys
import tarfile
from collections import Counter
from pathlib import Path


BASELINE = "3cbdc94"
ROOT = Path(__file__).resolve().parents[1]


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT)


def snapshot(revision):
    archive = git("archive", "--format=tar", revision, "src")
    with tarfile.open(fileobj=io.BytesIO(archive)) as files:
        return {
            entry.name: files.extractfile(entry).read().decode("utf-8")
            for entry in files if entry.isfile() and entry.name.endswith(".rs")
        }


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
            if words[index] == "expect":
                if not reason:
                    findings.append((("expect without reason", owner, tuple(payload)), positions[i]))
                continue
            # The plan explicitly permits a justified, item-local dead_code allowance.
            lint_names = payload[:payload.index("reason")] if "reason" in payload else payload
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


def shader_constants_only(path, text):
    if Path(path).name != "shaders.rs":
        return False
    # Only standalone embedded shader constants, never mixed Rust pipeline code.
    words, _ = rust_tokens(text)
    i = 0
    while i < len(words):
        if words[i:i + 1] == ["pub"]:
            i += 1
            if words[i:i + 1] == ["("]:
                i = words.index(")", i) + 1
        if (words[i:i + 1] != ["const"] or words[i + 2:i + 6] != [":", "&", "str", "="]
                or not words[i + 1].endswith("_HLSL")):
            return False
        if not re.fullmatch(r'r#*".*?"#*', words[i + 6], re.S) or words[i + 7:i + 8] != [";"]:
            return False
        i += 8
    return bool(words)


def audit_file(path, text, baseline, references):
    errors = []
    count = len(text.splitlines())
    old = baseline.get(path)
    old_fmt = None
    if old is None:
        limit = 800 if path.startswith("src/tests/") or Path(path).name == "tests.rs" else 600
        if count > limit:
            errors.append(f"new file has {count} physical lines (limit {limit})")
    else:
        old_count = len(old.splitlines())
        growth = count - old_count
        if old_count >= 800 and growth > 30 and not shader_constants_only(path, text):
            old_fmt = formatted(old)
            fmt_delta = len(old_fmt.splitlines()) - old_count
            errors.append(f"{count} lines vs {old_count} at {BASELINE}: {growth:+d} (limit +30); "
                          f"formatting the original alone: {fmt_delta:+d}; "
                          f"current vs formatted original: {growth - fmt_delta:+d}")

    rules = None
    reported = set()
    for revision, sources in references:
        prior = sources.get(path, "")
        if text == prior:
            continue
        if rules is None:
            rules = source_rules(text)
        excess = rule_excess(rules, source_rules(prior))
        if excess and prior:
            # rustfmt may add trailing commas or reorder use items. Compare against
            # its exact output as well, so formatting alone never creates a new block.
            prior_fmt = old_fmt if prior == old and old_fmt is not None else formatted(prior)
            still_new = set(rule_excess(rules, source_rules(prior_fmt)))
            excess = [item for item in excess if item in still_new]
        for (kind, _, _), line in excess:
            if (kind, line) not in reported:
                detail = " requires an adjacent // SAFETY: explanation" if kind == "unsafe" else ""
                errors.append(f"line {line}: new or modified {kind}{detail} (vs {revision})")
                reported.add((kind, line))
    if path in ("src/main.rs", "src/lib.rs"):
        root_rules = source_rules(text) if rules is None else rules
        for (kind, _, _), line in root_rules:
            if kind == "inner allow(dead_code)" and (kind, line) not in reported:
                errors.append(f"line {line}: crate-wide allow(dead_code) is prohibited")
    return errors


def main():
    baseline = snapshot(BASELINE)
    references = [(BASELINE, baseline)]
    if git("rev-parse", "HEAD") != git("rev-parse", BASELINE):
        references.append(("HEAD", snapshot("HEAD")))
        references.append(("HEAD^", snapshot("HEAD^")))
    paths = git("ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "src")
    checked, errors = 0, []
    for path in sorted(set(paths.decode().split("\0"))):
        current = ROOT / path
        if path.endswith(".rs") and current.is_file():
            checked += 1
            for issue in audit_file(path, current.read_text(encoding="utf-8"), baseline, references):
                errors.append(f"{path}: {issue}")
    for error in errors:
        print(error)
    print(f"Rust guardrails: {checked} files; {len(errors)} violations (baseline {BASELINE})")
    return bool(errors)


if __name__ == "__main__":
    sys.exit(main())
