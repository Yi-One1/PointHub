import type { ReactNode } from "react";
import {
  parseMarkdown,
  type MarkdownBlock,
  type MarkdownInline,
} from "./markdownParse.ts";

function renderInline(nodes: MarkdownInline[], keyPrefix: string): ReactNode[] {
  return nodes.map((node, idx) => {
    const key = `${keyPrefix}-${idx}`;
    switch (node.kind) {
      case "text":
        return node.text;
      case "code":
        return (
          <code className="md-code" key={key}>
            {node.text}
          </code>
        );
      case "strong":
        return <strong key={key}>{renderInline(node.children, key)}</strong>;
      case "em":
        return <em key={key}>{renderInline(node.children, key)}</em>;
      case "del":
        return <del key={key}>{renderInline(node.children, key)}</del>;
      case "link":
        return (
          <span className="md-link" key={key} title={node.href}>
            {renderInline(node.children, key)}
          </span>
        );
    }
  });
}

function renderBlocks(blocks: MarkdownBlock[], keyPrefix: string): ReactNode[] {
  return blocks.map((block, idx) => {
    const key = `${keyPrefix}-${idx}`;
    switch (block.kind) {
      case "heading":
        return (
          <div
            className={`md-h md-h${block.level}`}
            key={key}
            role="heading"
            aria-level={block.level}
          >
            {renderInline(block.children, key)}
          </div>
        );
      case "paragraph":
        return (
          <p className="md-p" key={key}>
            {renderInline(block.children, key)}
          </p>
        );
      case "list": {
        const items = block.items.map((item, n) => (
          <li className="md-li" key={`${key}-i${n}`}>
            {renderInline(item, `${key}-i${n}`)}
          </li>
        ));
        return block.ordered ? (
          <ol className="md-list" key={key} start={block.start}>
            {items}
          </ol>
        ) : (
          <ul className="md-list" key={key}>
            {items}
          </ul>
        );
      }
      case "quote":
        return (
          <blockquote className="md-quote" key={key}>
            {renderBlocks(block.blocks, `${key}-q`)}
          </blockquote>
        );
      case "code":
        return (
          <pre
            className="md-pre"
            data-lang={block.lang || undefined}
            key={key}
          >
            <code>{block.text}</code>
          </pre>
        );
      case "hr":
        return <hr className="md-hr" key={key} />;
    }
  });
}

/** 安全渲染 Release notes：所有文本经 React 转义，不直接注入 HTML。 */
export function Markdown({ source }: { source: string }) {
  return <>{renderBlocks(parseMarkdown(source), "md")}</>;
}