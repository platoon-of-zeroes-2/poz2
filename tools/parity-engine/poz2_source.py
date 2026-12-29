"""POZ2 side of the parity engine: what the Rust sources say, without building them.

Three things are read from the text of the crates:

* runtime code, with comments and test modules blanked out (line numbers kept);
* static tables and constants, parsed into plain Python values;
* string literals, per file, to tell which retail field names the code mentions.

This is text analysis. It proves that a name is absent; it never proves that a value
is used. `poz2-rgd` access tracing replaces it for that.
"""

import bisect
import re
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
RUNTIME_CRATES = ("poz2-sim", "poz2-render", "poz2-map", "poz2-art")
_TEST_MODULE = re.compile(
    r'#\[cfg\(test\)\]\s*(?:#\[path\s*=\s*"([^"]+)"\]\s*)?(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;')
READS_BLUEPRINTS = re.compile(r"\b(?:RgdTable|RgdValue|RgdFile|read_rgd|poz2_rgd)\b")


# ---------------------------------------------------------------------------
# Blanking comments and tests
# ---------------------------------------------------------------------------

_TOKEN = re.compile(
    r"""
    (?P<line>//[^\n]*)
  | (?P<block>/\*)
  | (?P<raw>\b(?:b|c)?r(?P<hash>\#*)")
  | (?P<text>"(?:[^"\\]|\\.)*")
  | (?P<char>'(?:[^'\\\n]|\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|.))')
    """,
    re.X | re.S,
)


def _blank(text):
    return re.sub(r"[^\n]", " ", text)


def strip_comments(text):
    """Source with comments blanked; strings and line breaks stay in place."""
    out = []
    pos = 0
    while True:
        match = _TOKEN.search(text, pos)
        if not match:
            out.append(text[pos:])
            return "".join(out)
        out.append(text[pos : match.start()])
        if match.group("line"):
            out.append(_blank(match.group()))
            pos = match.end()
        elif match.group("block"):
            depth, end = 1, match.end()
            while depth and end < len(text):
                found = re.compile(r"/\*|\*/").search(text, end)
                if not found:
                    end = len(text)
                    break
                depth += 1 if found.group() == "/*" else -1
                end = found.end()
            out.append(_blank(text[match.start() : end]))
            pos = end
        elif match.group("raw"):
            close = '"' + match.group("hash")
            end = text.find(close, match.end())
            end = len(text) if end < 0 else end + len(close)
            out.append(text[match.start() : end])
            pos = end
        else:
            out.append(match.group())
            pos = match.end()


def tokens(text):
    """Strings and chars in order as (start, end, body). Body is None for a char.

    A raw string can hold quotes, so the scan restarts after its real end.
    """
    pos = 0
    while match := _TOKEN.search(text, pos):
        start, pos = match.span()
        if match.group("raw"):
            close = '"' + match.group("hash")
            end = text.find(close, pos)
            body = text[pos : end if end >= 0 else len(text)]
            pos = len(text) if end < 0 else end + len(close)
            yield start, pos, body
        elif match.group("text"):
            yield start, pos, match.group("text")[1:-1]
        elif match.group("char"):
            yield start, pos, None


def mask_strings(text):
    """Same length text with string and char contents blanked, for brace counting."""
    out = []
    pos = 0
    for start, end, _ in tokens(text):
        out.append(text[pos:start])
        out.append(_blank(text[start:end]))
        pos = end
    out.append(text[pos:])
    return "".join(out)


def matching(masked, start, opening="{", closing="}"):
    """Index just past the bracket that closes the one at `start`."""
    depth = 0
    pair = re.compile(f"[{re.escape(opening)}{re.escape(closing)}]")
    for match in pair.finditer(masked, start):
        depth += 1 if match.group() == opening else -1
        if depth == 0:
            return match.end()
    return len(masked)


_TEST_ATTR = re.compile(r"#\[\s*(?:cfg\s*\(\s*(?:test|all\s*\(\s*test\b[^\]]*)\s*\)?|test)\s*[^\]]*\]")


def strip_tests(text, masked):
    """Blank every item under `#[cfg(test)]` or `#[test]`."""
    pieces = list(text)
    pos = 0
    while True:
        match = _TEST_ATTR.search(masked, pos)
        if not match:
            return "".join(pieces)
        body = re.compile(r"[{;]").search(masked, match.end())
        if not body:
            return "".join(pieces)
        end = body.end() if body.group() == ";" else matching(masked, body.start())
        for index in range(match.start(), end):
            if pieces[index] != "\n":
                pieces[index] = " "
        pos = end


# ---------------------------------------------------------------------------
# Parsing literals
# ---------------------------------------------------------------------------


class Name(str):
    """A Rust path such as `CrushTier::Light`. Compares equal to its last part too."""

    __slots__ = ()

    @property
    def leaf(self):
        return self.rsplit("::", 1)[-1]


class Call(tuple):
    """`path(arguments)`; `.name` is the path, the tuple holds the arguments."""

    def __new__(cls, name, args):
        self = super().__new__(cls, args)
        self.name = name
        return self


class Struct(dict):
    """`Path { field: value }`; `.name` is the path."""

    def __init__(self, name, fields):
        super().__init__(fields)
        self.name = name


_LEX = re.compile(
    r"""\s*(?:
      (?P<str>(?:b|c)?"(?:[^"\\]|\\.)*")
    | (?P<raw>(?:b|c)?r(?P<h>\#*)"(?P<rawbody>.*?)"(?P=h))
    | (?P<num>0x[0-9a-fA-F_]+(?:[iu](?:8|16|32|64|128|size))?|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?(?:_?(?:f32|f64|[iu](?:8|16|32|64|128|size)))?)
    | (?P<char>'(?:[^'\\]|\\.)')
    | (?P<path>[A-Za-z_][A-Za-z0-9_]*(?:::(?:<[^>]*>)?[A-Za-z_][A-Za-z0-9_]*)*)
    | (?P<punct>\.\.|=>|[\[\](){}&,:;.*/+\-|!\#<>=?])
    )""",
    re.X | re.S,
)


class ParseError(ValueError):
    pass


class _Parser:
    def __init__(self, text, pos, lookup):
        self.text = text
        self.pos = pos
        self.lookup = lookup
        self.token = None
        self.kind = None
        self.advance()

    def advance(self):
        match = _LEX.match(self.text, self.pos)
        if not match:
            raise ParseError(f"cannot read source near offset {self.pos}")
        self.pos = match.end()
        self.kind = match.lastgroup if match.lastgroup not in ("h", "rawbody") else "raw"
        if match.group("raw") is not None:
            self.kind, self.token = "raw", match.group("rawbody")
        else:
            self.token = match.group(self.kind)

    def expect(self, token):
        if self.token != token or self.kind != "punct":
            raise ParseError(f"expected {token}, found {self.token}")
        self.advance()

    def is_punct(self, token):
        return self.kind == "punct" and self.token == token

    def items(self, close):
        out = []
        while not self.is_punct(close):
            out.append(self.expression())
            if self.is_punct(";"):  # [value; count]
                self.advance()
                count = self.expression()
                out = out * int(count) if isinstance(count, (int, float)) else out
                break
            if self.is_punct(","):
                self.advance()
            elif not self.is_punct(close):
                raise ParseError(f"expected {close}, found {self.token}")
        self.advance()
        return out

    def expression(self):
        value = self.term()
        while self.kind == "punct" and self.token in "+-*/|" and self.token:
            operator = self.token
            self.advance()
            other = self.term()
            if isinstance(value, (int, float)) and isinstance(other, (int, float)):
                if operator == "+":
                    value = value + other
                elif operator == "-":
                    value = value - other
                elif operator == "*":
                    value = value * other
                elif operator == "/":
                    value = value / other if other else 0
                else:
                    value = int(value) | int(other)
            else:
                value = Name(f"{value}{operator}{other}")
        return value

    def term(self):
        while self.is_punct("#"):  # an attribute on a row
            self.advance()
            depth = 0
            while True:
                if self.is_punct("["):
                    depth += 1
                elif self.is_punct("]"):
                    depth -= 1
                self.advance()
                if not depth:
                    break
        if self.is_punct("&"):
            self.advance()
            return self.term()
        if self.is_punct("-"):
            self.advance()
            value = self.term()
            return -value if isinstance(value, (int, float)) else Name(f"-{value}")
        if self.is_punct("("):
            self.advance()
            start = self.pos
            values = self.items(")")
            inner = self.text[start : self.pos]
            if len(values) == 1 and not re.search(r",\s*\)\s*$", inner.rstrip()[: len(inner)]):
                return self.postfix(values[0])
            return tuple(values)
        if self.is_punct("["):
            self.advance()
            return self.items("]")
        kind, token = self.kind, self.token
        self.advance()
        if kind == "str":
            body = token[token.index('"') + 1 : -1]
            body = re.sub(r"\\\n\s*", "", body)
            return body.replace('\\"', '"').replace("\\n", "\n").replace("\\\\", "\\")
        if kind == "raw":
            return token
        if kind == "char":
            return token[1:-1]
        if kind == "num":
            if token.startswith("0x"):
                return int(re.sub(r"(?:[iu](?:8|16|32|64|128|size))$", "", token).replace("_", ""), 16)
            digits = re.sub(r"_?(?:f32|f64|[iu](?:8|16|32|64|128|size))$", "", token).replace("_", "")
            value = float(digits) if re.search(r"[.eE]", digits) else int(digits)
            if token.endswith(("f32", "f64")):
                value = float(value)
            return self.postfix(value)
        if kind == "path":
            if token in ("true", "false"):
                return token == "true"
            if self.is_punct("("):
                self.advance()
                return self.postfix(Call(token, self.items(")")))
            if self.is_punct("{") and token.rsplit("::", 1)[-1][0].isupper():
                return self.struct(token)
            found = self.lookup(token)
            return found if found is not None else self.postfix(Name(token))
        raise ParseError(f"unexpected {token}")

    def struct(self, name):
        self.advance()
        fields = {}
        while not self.is_punct("}"):
            if self.is_punct(".."):
                self.advance()
                self.expression()
                continue
            field = self.token
            self.advance()
            if self.is_punct(":"):
                self.advance()
                fields[field] = self.expression()
            else:
                fields[field] = self.lookup(field)
            if self.is_punct(","):
                self.advance()
        self.advance()
        return Struct(name, fields)

    def postfix(self, value):
        """Method calls on a literal, such as `30f32.to_radians()`, are kept as names."""
        while self.is_punct("."):
            self.advance()
            method = self.token
            self.advance()
            if self.is_punct("("):
                self.advance()
                self.items(")")
            value = Name(f"{value}.{method}()")
        return value


# ---------------------------------------------------------------------------
# Repository view
# ---------------------------------------------------------------------------


class File:
    def __init__(self, path):
        self.path = path
        self.name = path.relative_to(REPO).as_posix()
        self.crate = self.name.split("/")[1]
        self.raw = path.read_text(encoding="utf-8", errors="replace")
        code = strip_comments(self.raw)
        self.code = strip_tests(code, mask_strings(code))
        self._lines = None
        self._literals = None

    @property
    def is_test(self):
        name = self.path.name
        return (name.endswith(("_tests.rs", "_test.rs")) or name == "tests.rs"
                or "/tests/" in self.name or "/benches/" in self.name)

    @property
    def reads_blueprints(self):
        # Some files read records as JSON values; the `$REF` key gives those away.
        return bool(READS_BLUEPRINTS.search(self.code)) or '"$REF"' in self.code

    def test_modules(self):
        """Files and folders this file only compiles for tests."""
        folder = self.path.parent
        if self.path.name not in ("lib.rs", "main.rs", "mod.rs"):
            folder = folder / self.path.stem
        for match in _TEST_MODULE.finditer(strip_comments(self.raw)):
            if match.group(1):
                yield (self.path.parent / match.group(1)).resolve()
            else:
                yield folder / f"{match.group(2)}.rs"
                yield folder / match.group(2)

    def line(self, offset):
        if self._lines is None:
            self._lines = [m.start() for m in re.finditer("\n", self.raw)]
        return bisect.bisect_left(self._lines, offset) + 1

    @property
    def literals(self):
        if self._literals is None:
            # Token by token: a lone quote character must not flip what is inside a string.
            self._literals = {body for _, _, body in tokens(self.code) if body is not None}
        return self._literals


class Source:
    """Runtime (non-test) code of the simulation, the client and the map crate."""

    def __init__(self, root=REPO):
        self.files = {}
        found = [File(path) for crate in RUNTIME_CRATES
                 for path in sorted((root / "crates" / crate / "src").rglob("*.rs"))]
        test_only = {path for file in found for path in file.test_modules()}
        for file in found:
            if not (file.is_test or file.path in test_only or any(parent in test_only for parent in file.path.parents)):
                self.files[file.name] = file
        self.test_files = [file for file in found if file.name not in self.files]
        self._consts = None

    def __iter__(self):
        return iter(self.files.values())

    def file(self, suffix):
        for name, file in self.files.items():
            if name.endswith(suffix):
                return file
        return None

    def crate(self, name):
        return [file for file in self if file.crate == name]

    # -- constants ----------------------------------------------------------

    _CONST = re.compile(
        r"\b(?:const|static)\s+(?:mut\s+)?([A-Z][A-Z0-9_]*)\s*:\s*", re.S)

    @property
    def consts(self):
        """Constant name -> [(file, name offset, value offset)]."""
        if self._consts is None:
            self._consts = {}
            for file in self:
                for match in self._CONST.finditer(file.code):
                    at = self._value_offset(file.code, match.end())
                    if at is not None:
                        self._consts.setdefault(match.group(1), []).append(
                            (file, match.start(1), at))
        return self._consts

    @staticmethod
    def _value_offset(code, pos):
        """Past the `=` that ends a type; `;` inside `[T; N]` does not end it."""
        depth = 0
        for index in range(pos, min(len(code), pos + 2000)):
            char = code[index]
            if char in "[(<{":
                depth += 1
            elif char in "])>}" and code[index - 1] != "-":
                depth -= 1
            elif char == "=" and depth <= 0:
                return index + 1
            elif char == ";" and depth <= 0:
                return None
        return None

    def const(self, name, near=None, crate=None, _depth=0):
        """Parsed value of a constant, or None when absent or not a literal."""
        leaf = name.rsplit("::", 1)[-1]
        found = [item for item in self.consts.get(leaf, ()) if crate is None or item[0].crate == crate]
        if not found or _depth > 6:
            return None
        if near is not None:
            found = sorted(found, key=lambda item: item[0] is not near)
        file, _, at = found[0]

        def lookup(token):
            last = token.rsplit("::", 1)[-1]
            if not re.fullmatch(r"[A-Z][A-Z0-9_]+", last) or last == leaf:
                return None
            return self.const(last, file, None, _depth + 1)

        try:
            return _Parser(file.code, at, lookup).expression()
        except (ParseError, IndexError):
            return None

    def const_site(self, name, crate=None):
        found = [item for item in self.consts.get(name, ()) if crate is None or item[0].crate == crate]
        if not found:
            return None
        file, start, _ = found[0]
        return f"{file.name}:{file.line(start)}"

    # -- text ---------------------------------------------------------------

    def find(self, pattern, crates=RUNTIME_CRATES):
        """(site, match) of a regular expression in runtime code."""
        expression = re.compile(pattern) if isinstance(pattern, str) else pattern
        for file in self:
            if file.crate in crates:
                for match in expression.finditer(file.code):
                    yield f"{file.name}:{file.line(match.start())}", match

    def mentions(self, word, crates=RUNTIME_CRATES):
        """First runtime site that names `word`, or None."""
        expression = re.compile(rf"(?<![A-Za-z0-9_]){re.escape(word)}(?![A-Za-z0-9_])")
        for file in self:
            if file.crate in crates:
                match = expression.search(file.code)
                if match:
                    return f"{file.name}:{file.line(match.start())}"
        return None

    @staticmethod
    def without(file, names):
        """Code of a file with the bodies of some functions blanked."""
        code = file.code
        for name in names:
            for match in re.finditer(rf"\bfn\s+{re.escape(name)}\s*(?:<[^>]*>)?\s*\(", file.code):
                masked = mask_strings(file.code)
                brace = masked.find("{", match.end())
                end = matching(masked, brace)
                code = code[:brace] + re.sub(r"[^\n]", " ", code[brace:end]) + code[end:]
        return code

    def function(self, name, crate=None, near=None):
        """(site, body text) of a function. `near` is the end of a file name, for common names."""
        expression = re.compile(rf"\bfn\s+{re.escape(name)}\s*(?:<[^>]*>)?\s*\(")
        for file in self:
            if (crate and file.crate != crate) or (near and not file.name.endswith(near)):
                continue
            match = expression.search(file.code)
            if match:
                masked = mask_strings(file.code)
                brace = masked.find("{", match.end())
                return f"{file.name}:{file.line(match.start())}", file.code[brace : matching(masked, brace)]
        return None, ""


def decide(code, truth):
    """Follow the `if`/`else` chain of a small function body and return the text it answers.

    `truth(condition)` says whether one operand of a condition holds; operands are joined by `||`.
    Enough for the functions that sort blueprints by parts of their name.
    """
    masked = mask_strings(code)
    at = 1 if code.startswith("{") else 0
    end = len(code.rstrip())
    if code.startswith("{"):
        end -= 1
    while at < end:
        rest = masked[at:end]
        blank = len(rest) - len(rest.lstrip())
        if blank:
            at += blank
            continue
        if re.match(r"if\b", rest):
            taken = False
            while True:
                brace = masked.index("{", at)
                close = matching(masked, brace)
                condition = code[at + 2 : brace]
                holds = any(truth(part) for part in _operands(condition))
                if holds and not taken:
                    taken = True
                    answer = decide(code[brace:close], truth)
                    if answer is not None:
                        return answer
                at = close
                tail = re.match(r"\s*else\s*(if\b)?", masked[at:end])
                if not tail:
                    break
                if tail.group(1):
                    at += tail.end() - 2
                    continue
                brace = masked.index("{", at)
                close = matching(masked, brace)
                if not taken:
                    answer = decide(code[brace:close], truth)
                    if answer is not None:
                        return answer
                at = close
                break
            continue
        semi = rest.find(";")
        if rest.startswith("return") and semi >= 0:
            return code[at + 6 : at + semi].strip()
        if semi < 0:
            return code[at:end].strip() or None
        at += semi + 1
    return None


def _operands(condition):
    masked = mask_strings(condition)
    parts, depth, start = [], 0, 0
    for index, char in enumerate(masked):
        if char in "([{":
            depth += 1
        elif char in ")]}":
            depth -= 1
        elif depth == 0 and masked.startswith("||", index):
            parts.append(condition[start:index])
            start = index + 2
    return parts + [condition[start:]]
