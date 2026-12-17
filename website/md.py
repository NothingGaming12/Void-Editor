"""A small Markdown to HTML converter for the Void Editor guide.

It covers the GitHub-flavoured subset the guide and the changelog use:
ATX headings (with GitHub-style ids), paragraphs, fenced code blocks,
pipe tables, nested ordered / unordered lists (any indent), block quotes,
horizontal rules, and inline code, links, images, autolinks, bold, italic
and backslash escapes. Raw HTML is escaped, never passed through.

Standard library only. `convert(text, link=..., image=...)` returns
`(html, headings)`, where headings is a list of (level, id, plain text).
"""

from __future__ import annotations

import html
import re
import unicodedata

__all__ = ["convert", "inline", "slugify", "plain"]

_FENCE = re.compile(r"^(\s*)(```+|~~~+)\s*([\w+-]*)\s*$")
_HEADING = re.compile(r"^(#{1,6})\s+(.*?)\s*#*\s*$")
_ITEM = re.compile(r"^( *)([-*+]|\d{1,9}[.)])( +|$)(.*)$")
_HR = re.compile(r"^ {0,3}([-*_])( *\1){2,} *$")
_TABLE_SEP = re.compile(r"^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$")
_ESCAPABLE = "\\`*_{}[]()#+-.!|<>~"


def slugify(text: str, seen: dict[str, int] | None = None) -> str:
    """GitHub's heading anchor: lower case, punctuation dropped, spaces to hyphens."""
    s = text.strip().lower()
    s = "".join(c for c in s if c in " -_" or unicodedata.category(c)[0] in "LN")
    s = s.replace(" ", "-")
    if seen is not None:
        n = seen.get(s, 0)
        seen[s] = n + 1
        if n:
            s = f"{s}-{n}"
    return s


def plain(md_inline: str) -> str:
    """The visible text of an inline fragment (for slugs, titles and search)."""
    t = re.sub(r"!\[([^\]]*)\]\([^)]*\)", r"\1", md_inline)
    t = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", t)
    t = re.sub(r"`([^`]*)`", r"\1", t)
    t = re.sub(r"\\(.)", r"\1", t)
    t = re.sub(r"(\*\*|__)(.+?)\1", r"\2", t)
    t = re.sub(r"(?<![\w*])\*(?!\s)(.+?)(?<!\s)\*", r"\1", t)
    return t.strip()


class _Ctx:
    def __init__(self, link, image):
        self.link = link or (lambda href: href)
        self.image = image
        self.headings: list[tuple[int, str, str]] = []
        self.seen: dict[str, int] = {}


def convert(text: str, link=None, image=None, shift: int = 0):
    """Markdown to HTML. `link(href) -> href` rewrites link targets; `image(src, alt) -> html or None`
    renders images; `shift` moves heading levels down (1 turns `#` into `<h2>`)."""
    ctx = _Ctx(link, image)
    ctx.shift = shift
    lines = text.replace("\r\n", "\n").replace("\t", "    ").split("\n")
    return _blocks(lines, ctx), ctx.headings


# ---------------------------------------------------------------- blocks


def _indent(line: str) -> int:
    return len(line) - len(line.lstrip(" "))


def _blocks(lines: list[str], ctx: _Ctx, tight: bool = False) -> str:
    out: list[str] = []
    i, n = 0, len(lines)
    while i < n:
        line = lines[i]
        if not line.strip():
            i += 1
            continue
        m = _FENCE.match(line)
        if m:
            ind, fence, lang = len(m.group(1)), m.group(2), m.group(3)
            body = []
            i += 1
            closing = re.compile(r"^\s*" + re.escape(fence[0]) + "{" + str(len(fence)) + r",}\s*$")
            while i < n and not closing.match(lines[i]):
                body.append(lines[i][ind:] if _indent(lines[i]) >= ind else lines[i].lstrip())
                i += 1
            i += 1  # closing fence
            cls = f' class="language-{html.escape(lang)}"' if lang else ""
            data = f' data-lang="{html.escape(lang)}"' if lang else ""
            out.append(f"<pre{data}><code{cls}>{html.escape(chr(10).join(body))}</code></pre>")
            continue
        m = _HEADING.match(line)
        if m and _indent(line) < 4:
            level = min(6, len(m.group(1)) + getattr(ctx, "shift", 0))
            raw = m.group(2)
            hid = slugify(plain(raw), ctx.seen)
            ctx.headings.append((level, hid, plain(raw)))
            out.append(f'<h{level} id="{hid}">{_inline(raw, ctx)}</h{level}>')
            i += 1
            continue
        if _HR.match(line):
            out.append("<hr>")
            i += 1
            continue
        if line.lstrip().startswith("|") and i + 1 < n and _TABLE_SEP.match(lines[i + 1]):
            j = i + 2
            while j < n and lines[j].strip().startswith("|"):
                j += 1
            out.append(_table(lines[i], lines[i + 1], lines[i + 2 : j], ctx))
            i = j
            continue
        if line.lstrip().startswith(">"):
            j = i
            quote = []
            while j < n and lines[j].strip() and lines[j].lstrip().startswith(">"):
                quote.append(re.sub(r"^\s*> ?", "", lines[j]))
                j += 1
            out.append(f"<blockquote>{_blocks(quote, ctx)}</blockquote>")
            i = j
            continue
        if _ITEM.match(line):
            i, block = _list(lines, i, ctx)
            out.append(block)
            continue
        # paragraph: until a blank line or the start of another block
        para = [line.strip()]
        i += 1
        while i < n and lines[i].strip():
            nxt = lines[i]
            if (
                _FENCE.match(nxt)
                or _HEADING.match(nxt)
                or _HR.match(nxt)
                or nxt.lstrip().startswith(">")
                or (_ITEM.match(nxt) and _ITEM.match(nxt).group(4).strip())
                or (nxt.lstrip().startswith("|") and i + 1 < n and _TABLE_SEP.match(lines[i + 1]))
            ):
                break
            para.append(nxt.strip())
            i += 1
        body = _inline("\n".join(para), ctx)
        out.append(body if tight else f"<p>{body}</p>")
    return "\n".join(out)


def _list(lines: list[str], start: int, ctx: _Ctx) -> tuple[int, str]:
    first = _ITEM.match(lines[start])
    base = len(first.group(1))
    ordered = first.group(2)[0].isdigit()
    items: list[list[str]] = []
    loose = False
    i, n = start, len(lines)
    blank_before = False
    while i < n:
        line = lines[i]
        if not line.strip():
            blank_before = True
            i += 1
            continue
        m = _ITEM.match(line)
        ind = _indent(line)
        if m and ind == base and (m.group(2)[0].isdigit()) == ordered:
            if blank_before and items:
                loose = True
            content_col = ind + len(m.group(2)) + len(m.group(3) or " ")
            items.append([m.group(4)])
            items[-1].append(f"\0{content_col}")  # remembers the item's content column
            blank_before = False
            i += 1
            continue
        if ind > base or (not blank_before and not m and items and ind <= base and not _starts_block(line)):
            # child content, or a lazy continuation line of the item's paragraph
            if blank_before and ind <= base:
                break
            if blank_before:
                items[-1].append("")
            items[-1].append(line)
            blank_before = False
            i += 1
            continue
        break
    tag = "ol" if ordered else "ul"
    start_attr = ""
    if ordered:
        num = int(re.match(r"\d+", first.group(2)).group())
        if num != 1:
            start_attr = f' start="{num}"'
    parts = [f"<{tag}{start_attr}>"]
    for item in items:
        head = item[0]
        col = int(item[1][1:])
        rest = item[2:]
        body = [head] + [ln[col:] if _indent(ln) >= col else ln.lstrip() for ln in rest]
        parts.append(f"<li>{_blocks(body, ctx, tight=not loose)}</li>")
    parts.append(f"</{tag}>")
    return i, "".join(parts)


def _starts_block(line: str) -> bool:
    return bool(
        _FENCE.match(line) or _HEADING.match(line) or _HR.match(line) or line.lstrip().startswith(("|", ">"))
    )


def _split_row(row: str) -> list[str]:
    row = row.strip()
    if row.startswith("|"):
        row = row[1:]
    if row.endswith("|") and not row.endswith("\\|"):
        row = row[:-1]
    cells, cur, code = [], "", False
    k = 0
    while k < len(row):
        c = row[k]
        if c == "\\" and k + 1 < len(row) and row[k + 1] == "|":
            cur += "|"
            k += 2
            continue
        if c == "`":
            code = not code
        if c == "|" and not code:
            cells.append(cur.strip())
            cur = ""
        else:
            cur += c
        k += 1
    cells.append(cur.strip())
    return cells


def _table(head: str, sep: str, rows: list[str], ctx: _Ctx) -> str:
    aligns = []
    for cell in _split_row(sep):
        left, right = cell.startswith(":"), cell.endswith(":")
        aligns.append("center" if left and right else "right" if right else "left" if left else "")

    def cell(tag, text, k):
        a = aligns[k] if k < len(aligns) and aligns[k] else ""
        style = f' class="al-{a}"' if a else ""
        return f"<{tag}{style}>{_inline(text, ctx)}</{tag}>"

    h = "".join(cell("th", t, k) for k, t in enumerate(_split_row(head)))
    body = "".join("<tr>" + "".join(cell("td", t, k) for k, t in enumerate(_split_row(r))) + "</tr>" for r in rows)
    return f'<div class="table-wrap"><table><thead><tr>{h}</tr></thead><tbody>{body}</tbody></table></div>'


# ---------------------------------------------------------------- inline


def inline(text: str, link=None) -> str:
    """Inline Markdown only (for one-line fragments such as changelog bullets)."""
    return _inline(text, _Ctx(link, None))


def _inline(text: str, ctx: _Ctx) -> str:
    stash: list[str] = []

    def keep(s: str) -> str:
        stash.append(s)
        return f"\x01{len(stash) - 1}\x02"

    # code spans
    def code(m):
        return keep(f"<code>{html.escape(m.group(2).strip() if m.group(2).strip() else m.group(2))}</code>")

    text = re.sub(r"(`+)(.+?)\1", code, text, flags=re.S)
    # backslash escapes
    text = re.sub(r"\\([" + re.escape(_ESCAPABLE) + r"])", lambda m: keep(html.escape(m.group(1))), text)
    # autolinks <https://...>
    text = re.sub(
        r"<(https?://[^\s>]+)>",
        lambda m: keep(_a(ctx.link(m.group(1)), html.escape(m.group(1)))),
        text,
    )
    # images
    def img(m):
        alt, src = m.group(1), m.group(2).split(" ")[0]
        if ctx.image:
            r = ctx.image(src, plain(alt))
            if r:
                return keep(r)
        return keep(f'<img src="{html.escape(src)}" alt="{html.escape(plain(alt))}" loading="lazy">')

    text = re.sub(r"!\[([^\]]*)\]\(([^)\s]+(?: \"[^\"]*\")?)\)", img, text)

    # links (text may hold inline markup, but no nested brackets)
    def link(m):
        label = _emph(m.group(1))
        href = m.group(2).split(" ")[0]
        return keep(_a(ctx.link(href), label))

    text = re.sub(r"\[((?:[^\[\]]|\x01\d+\x02)+)\]\(([^)\s]+(?: \"[^\"]*\")?)\)", link, text)
    text = _emph(text)
    text = text.replace("  \n", "<br>\n")
    while "\x01" in text:
        text = re.sub(r"\x01(\d+)\x02", lambda m: stash[int(m.group(1))], text)
    return text


def _emph(text: str) -> str:
    """Escape HTML and apply bold / italic; stash placeholders pass through."""
    text = html.escape(text, quote=False)
    text = re.sub(r"(\*\*|__)(?=\S)(.+?)(?<=\S)\1", r"<strong>\2</strong>", text, flags=re.S)
    text = re.sub(r"(?<![\w*])\*(?=[^\s*])(.+?)(?<=[^\s*])\*(?![\w*])", r"<em>\1</em>", text, flags=re.S)
    text = re.sub(r"(?<![\w_])_(?=\S)(.+?)(?<=\S)_(?![\w_])", r"<em>\1</em>", text, flags=re.S)
    return text


def _a(href: str, label: str) -> str:
    ext = href.startswith(("http://", "https://"))
    attrs = ' rel="noopener"' if ext else ""
    return f'<a href="{html.escape(href)}"{attrs}>{label}</a>'
