/**
 * 更新说明用的轻量 Markdown 解析器：只产出数据节点，不拼 HTML。
 * 覆盖 Release notes 常见写法：标题、段落、粗体/斜体/删除线、行内代码、
 * 围栏代码块、有序/无序列表、引用、链接、分隔线。
 */

export type MarkdownInline =
  | { kind: "text"; text: string }
  | { kind: "code"; text: string }
  | { kind: "strong"; children: MarkdownInline[] }
  | { kind: "em"; children: MarkdownInline[] }
  | { kind: "del"; children: MarkdownInline[] }
  | { kind: "link"; href: string; children: MarkdownInline[] };

export type MarkdownBlock =
  | { kind: "heading"; level: number; children: MarkdownInline[] }
  | { kind: "paragraph"; children: MarkdownInline[] }
  | {
      kind: "list";
      ordered: boolean;
      start: number;
      items: MarkdownInline[][];
    }
  | { kind: "quote"; blocks: MarkdownBlock[] }
  | { kind: "code"; lang: string; text: string }
  | { kind: "hr" };

const CJK = /[\u3000-\u303f\u3400-\u4dbf\u4e00-\u9fff\uff00-\uffef]/;

/** 中文折行直接拼起来，避免在句子中间多出空格；英文折行仍补空格。 */
function joinWrappedLines(lines: string[]): string {
  let out = "";
  for (const raw of lines) {
    const line = raw.trim();
    if (!line) continue;
    if (!out) {
      out = line;
      continue;
    }
    const prev = out[out.length - 1];
    const next = line[0];
    out += CJK.test(prev) || CJK.test(next) ? line : ` ${line}`;
  }
  return out;
}

function isEscaped(text: string, index: number): boolean {
  let backslashes = 0;
  for (let i = index - 1; i >= 0 && text[i] === "\\"; i--) backslashes++;
  return backslashes % 2 === 1;
}

function findClosingMarker(
  text: string,
  marker: string,
  from: number,
): number {
  let pos = text.indexOf(marker, from);
  while (pos !== -1) {
    if (!isEscaped(text, pos) && pos > from) return pos;
    pos = text.indexOf(marker, pos + marker.length);
  }
  return -1;
}

function findClosingSingle(text: string, marker: string, from: number): number {
  for (let pos = from; pos < text.length; pos++) {
    if (text[pos] !== marker || isEscaped(text, pos)) continue;
    if (marker === "*") {
      if (text[pos + 1] === "*" || text[pos - 1] === "*") {
        if (text[pos + 1] === "*") pos++;
        continue;
      }
    }
    if (pos > from && !/\s/.test(text[pos - 1])) return pos;
  }
  return -1;
}

function isWordChar(ch: string | undefined): boolean {
  return Boolean(ch && /[A-Za-z0-9]/.test(ch));
}

type LinkMatch = { label: string; href: string; end: number };

function parseLinkAt(text: string, start: number): LinkMatch | null {
  if (text[start] !== "[") return null;
  let depth = 1;
  let i = start + 1;
  for (; i < text.length; i++) {
    if (text[i] === "\\") {
      i++;
      continue;
    }
    if (text[i] === "[") depth++;
    else if (text[i] === "]") {
      depth--;
      if (depth === 0) break;
    }
  }
  if (depth !== 0 || text[i + 1] !== "(") return null;
  let paren = 1;
  let p = i + 2;
  for (; p < text.length; p++) {
    if (text[p] === "\\") {
      p++;
      continue;
    }
    if (text[p] === "(") paren++;
    else if (text[p] === ")") {
      paren--;
      if (paren === 0) break;
    }
  }
  if (paren !== 0) return null;
  const rawHref = text.slice(i + 2, p).trim();
  const href = rawHref.split(/\s+/)[0]?.replace(/^<|>$/g, "") ?? "";
  if (!href) return null;
  return { label: text.slice(start + 1, i), href, end: p + 1 };
}

export function parseInline(text: string): MarkdownInline[] {
  const out: MarkdownInline[] = [];
  let buf = "";
  const flush = () => {
    if (buf) {
      out.push({ kind: "text", text: buf });
      buf = "";
    }
  };

  let i = 0;
  while (i < text.length) {
    const ch = text[i];

    if (ch === "\\" && i + 1 < text.length) {
      buf += text[i + 1];
      i += 2;
      continue;
    }

    if (ch === "`") {
      let run = 1;
      while (text[i + run] === "`") run++;
      const fence = "`".repeat(run);
      let search = i + run;
      let matched = false;
      while (search < text.length) {
        const idx = text.indexOf(fence, search);
        if (idx === -1) break;
        const before = text[idx - 1];
        const after = text[idx + run];
        if (before !== "`" && after !== "`") {
          let code = text.slice(i + run, idx).replace(/\n/g, " ");
          if (
            code.length >= 2 &&
            code.startsWith(" ") &&
            code.endsWith(" ") &&
            code.trim() !== ""
          ) {
            code = code.slice(1, -1);
          }
          flush();
          out.push({ kind: "code", text: code });
          i = idx + run;
          matched = true;
          break;
        }
        search = idx + 1;
      }
      if (matched) continue;
      buf += fence;
      i += run;
      continue;
    }

    if ((ch === "*" || ch === "_") && text[i + 1] === ch) {
      const marker = ch + ch;
      const intraword = ch === "_" && isWordChar(text[i - 1]);
      if (!intraword) {
        const close = findClosingMarker(text, marker, i + 2);
        if (close > i + 2) {
          flush();
          out.push({
            kind: "strong",
            children: parseInline(text.slice(i + 2, close)),
          });
          i = close + 2;
          continue;
        }
      }
    }

    if (ch === "~" && text[i + 1] === "~") {
      const close = findClosingMarker(text, "~~", i + 2);
      if (close > i + 2) {
        flush();
        out.push({
          kind: "del",
          children: parseInline(text.slice(i + 2, close)),
        });
        i = close + 2;
        continue;
      }
    }

    if (ch === "!" && text[i + 1] === "[") {
      const image = parseLinkAt(text, i + 1);
      if (image) {
        flush();
        out.push({
          kind: "link",
          href: image.href,
          children: parseInline(image.label || image.href),
        });
        i = image.end;
        continue;
      }
    }

    if (ch === "[") {
      const link = parseLinkAt(text, i);
      if (link) {
        flush();
        out.push({
          kind: "link",
          href: link.href,
          children: parseInline(link.label || link.href),
        });
        i = link.end;
        continue;
      }
    }

    if (ch === "*" || ch === "_") {
      const intraword = ch === "_" && isWordChar(text[i - 1]);
      if (
        !intraword &&
        text[i + 1] &&
        !/\s/.test(text[i + 1]) &&
        text[i + 1] !== ch
      ) {
        const close = findClosingSingle(text, ch, i + 1);
        if (close > i + 1) {
          if (ch === "_" && isWordChar(text[close + 1])) {
            // 词内下划线不当作强调，继续按普通文本处理
          } else {
            flush();
            out.push({
              kind: "em",
              children: parseInline(text.slice(i + 1, close)),
            });
            i = close + 1;
            continue;
          }
        }
      }
    }

    buf += ch;
    i++;
  }
  flush();
  return out;
}

type ListMarker = { ordered: boolean; start: number; content: string };

function parseListMarker(line: string): ListMarker | null {
  const body = line.replace(/^ {1,3}/, "");
  const unordered = body.match(/^[-*+]\s+(.*)$/);
  if (unordered) {
    return { ordered: false, start: 1, content: unordered[1].trim() };
  }
  const ordered = body.match(/^(\d{1,9})[.)]\s+(.*)$/);
  if (ordered) {
    return {
      ordered: true,
      start: Number(ordered[1]),
      content: ordered[2].trim(),
    };
  }
  return null;
}

function isBlockStart(line: string): boolean {
  const trimmed = line.trim();
  if (!trimmed) return false;
  if (/^(`{3,}|~{3,})/.test(trimmed)) return true;
  if (/^#{1,6}\s+/.test(trimmed)) return true;
  if (/^>/.test(trimmed)) return true;
  if (/^([-*_])(?:\s*\1){2,}\s*$/.test(trimmed)) return true;
  return parseListMarker(line) !== null;
}

export function parseMarkdown(source: string): MarkdownBlock[] {
  const lines = source.replace(/\r\n?/g, "\n").split("\n");
  const blocks: MarkdownBlock[] = [];
  let i = 0;

  while (i < lines.length) {
    const raw = lines[i];
    const trimmed = raw.trim();
    if (!trimmed) {
      i++;
      continue;
    }

    const fence = raw.match(/^\s{0,3}(`{3,}|~{3,})(.*)$/);
    if (fence) {
      const marker = fence[1][0];
      const minLen = fence[1].length;
      const lang = fence[2].trim().split(/\s+/)[0] ?? "";
      const codeLines: string[] = [];
      i++;
      while (i < lines.length) {
        const close = lines[i].match(/^\s{0,3}(`{3,}|~{3,})\s*$/);
        if (close && close[1][0] === marker && close[1].length >= minLen) {
          i++;
          break;
        }
        codeLines.push(lines[i]);
        i++;
      }
      blocks.push({ kind: "code", lang, text: codeLines.join("\n") });
      continue;
    }

    const heading = raw.match(/^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$/);
    if (heading) {
      blocks.push({
        kind: "heading",
        level: heading[1].length,
        children: parseInline(heading[2].trim()),
      });
      i++;
      continue;
    }

    if (/^\s{0,3}([-*_])(?:\s*\1){2,}\s*$/.test(raw)) {
      blocks.push({ kind: "hr" });
      i++;
      continue;
    }

    if (/^\s{0,3}>\s?/.test(raw)) {
      const quoteLines: string[] = [];
      while (i < lines.length && /^\s{0,3}>\s?/.test(lines[i])) {
        quoteLines.push(lines[i].replace(/^\s{0,3}>\s?/, ""));
        i++;
      }
      blocks.push({
        kind: "quote",
        blocks: parseMarkdown(quoteLines.join("\n")),
      });
      continue;
    }

    const marker = parseListMarker(raw);
    if (marker) {
      const ordered = marker.ordered;
      const start = marker.start;
      const items: MarkdownInline[][] = [];
      let stopList = false;

      while (i < lines.length && !stopList) {
        const current = parseListMarker(lines[i]);
        if (!current || current.ordered !== ordered) break;
        const contentLines = [current.content];
        i++;

        while (i < lines.length) {
          const line = lines[i];
          if (!line.trim()) {
            let k = i + 1;
            while (k < lines.length && !lines[k].trim()) k++;
            const nextMarker =
              k < lines.length ? parseListMarker(lines[k]) : null;
            if (nextMarker && nextMarker.ordered === ordered) {
              i = k;
              break;
            }
            i = k;
            stopList = true;
            break;
          }
          const nextMarker = parseListMarker(line);
          if (nextMarker) {
            if (nextMarker.ordered === ordered) break;
            stopList = true;
            break;
          }
          if (isBlockStart(line)) {
            stopList = true;
            break;
          }
          contentLines.push(line.trim());
          i++;
        }

        items.push(parseInline(joinWrappedLines(contentLines)));
        if (stopList) break;
        if (i < lines.length) {
          const nextMarker = parseListMarker(lines[i]);
          if (!nextMarker || nextMarker.ordered !== ordered) break;
        }
      }

      blocks.push({ kind: "list", ordered, start, items });
      continue;
    }

    const paraLines: string[] = [];
    while (i < lines.length) {
      const line = lines[i];
      if (!line.trim()) break;
      if (paraLines.length > 0 && isBlockStart(line)) break;
      paraLines.push(line.trim());
      i++;
    }
    blocks.push({
      kind: "paragraph",
      children: parseInline(joinWrappedLines(paraLines)),
    });
  }

  return blocks;
}