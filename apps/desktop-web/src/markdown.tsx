import React, { useMemo, useState } from 'react';
import { marked, type Token, type Tokens } from 'marked';
import { openExternalUrl } from './api';

interface MarkdownViewProps {
  source: string;
  onAccent?: boolean;
  streaming?: boolean;
  onCopyToast?: (msg: string) => void;
}

const KEYWORDS = new Set([
  'async', 'await', 'break', 'case', 'catch', 'class', 'const', 'continue', 'def', 'default',
  'delete', 'do', 'else', 'enum', 'export', 'extends', 'false', 'finally', 'fn', 'for', 'from',
  'func', 'function', 'if', 'impl', 'import', 'in', 'interface', 'let', 'loop', 'match', 'mod',
  'mut', 'new', 'None', 'null', 'package', 'private', 'pub', 'public', 'raise', 'ref', 'return',
  'self', 'Self', 'static', 'struct', 'super', 'switch', 'this', 'throw', 'trait', 'true', 'True',
  'False', 'try', 'type', 'typeof', 'undefined', 'use', 'var', 'void', 'where', 'while', 'yield',
  'SELECT', 'FROM', 'WHERE', 'INSERT', 'INTO', 'VALUES', 'UPDATE', 'SET', 'DELETE', 'CREATE',
  'TABLE', 'JOIN', 'ORDER', 'BY', 'LIMIT', 'AND', 'OR', 'NOT',
]);

function highlightCode(code: string, lang: string, onAccent: boolean): React.ReactNode {
  const l = lang.toLowerCase();
  const isJson = l === 'json' || l === 'jsonc';
  // Lightweight safe tokenizer for comments, strings, numbers, and keywords
  const regex = /(\/\/[^\n]*|#[^\n]*|\/\*[\s\S]*?\*\/|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`|\b\d+(?:\.\d+)?\b|\b[A-Za-z_][A-Za-z0-9_]*\b)/g;
  const nodes: React.ReactNode[] = [];
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  let k = 0;

  while ((match = regex.exec(code)) !== null) {
    if (match.index > lastIndex) {
      nodes.push(code.slice(lastIndex, match.index));
    }
    const tok = match[0];
    let color: string | undefined;

    if (tok.startsWith('//') || tok.startsWith('/*') || (tok.startsWith('#') && !isJson)) {
      color = onAccent ? 'rgba(255,255,255,0.62)' : 'var(--v-syn-comment)';
    } else if (tok.startsWith('"') || tok.startsWith("'") || tok.startsWith('`')) {
      const rest = code.slice(match.index + tok.length);
      if (isJson && /^\s*:/.test(rest)) {
        color = onAccent ? '#bae6fd' : 'var(--v-syn-key)';
      } else {
        color = onAccent ? '#fde68a' : 'var(--v-syn-string)';
      }
    } else if (/^\d/.test(tok)) {
      color = onAccent ? '#a7f3d0' : 'var(--v-syn-number)';
    } else if (KEYWORDS.has(tok)) {
      color = onAccent ? '#ddd6fe' : 'var(--v-syn-keyword)';
    }

    if (color) {
      nodes.push(
        <span key={k++} style={{ color }}>
          {tok}
        </span>
      );
    } else {
      nodes.push(tok);
    }
    lastIndex = match.index + tok.length;
  }
  if (lastIndex < code.length) {
    nodes.push(code.slice(lastIndex));
  }
  return nodes;
}

function renderInlineTokens(
  tokens: Token[] | undefined,
  onAccent: boolean,
  keyPrefix: string
): React.ReactNode {
  if (!tokens || tokens.length === 0) return null;
  return tokens.map((tok, i) => {
    const key = `${keyPrefix}-${i}`;
    switch (tok.type) {
      case 'text': {
        const t = tok as Tokens.Text;
        if (t.tokens && t.tokens.length > 0) {
          return <React.Fragment key={key}>{renderInlineTokens(t.tokens, onAccent, key)}</React.Fragment>;
        }
        return <React.Fragment key={key}>{t.text}</React.Fragment>;
      }
      case 'strong': {
        const t = tok as Tokens.Strong;
        return <strong key={key} className="font-semibold">{renderInlineTokens(t.tokens, onAccent, key)}</strong>;
      }
      case 'em': {
        const t = tok as Tokens.Em;
        return <em key={key} className="italic">{renderInlineTokens(t.tokens, onAccent, key)}</em>;
      }
      case 'del': {
        const t = tok as Tokens.Del;
        return <del key={key} className="line-through opacity-80">{renderInlineTokens(t.tokens, onAccent, key)}</del>;
      }
      case 'codespan': {
        const t = tok as Tokens.Codespan;
        return (
          <code
            key={key}
            className="px-1.5 py-0.5 rounded font-mono text-[12px] break-all"
            style={{
              background: onAccent ? 'rgba(255,255,255,0.22)' : 'var(--v-code-bg)',
              color: onAccent ? '#ffffff' : 'var(--v-accent-text)',
            }}
          >
            {t.text}
          </code>
        );
      }
      case 'link': {
        const t = tok as Tokens.Link;
        return (
          <a
            key={key}
            href={t.href}
            onClick={(e) => {
              e.preventDefault();
              void openExternalUrl(t.href);
            }}
            className="underline break-all cursor-pointer hover:opacity-80"
            style={{ color: onAccent ? '#e0f2fe' : 'var(--v-accent-text)' }}
          >
            {renderInlineTokens(t.tokens, onAccent, key) || t.text}
          </a>
        );
      }
      case 'br':
        return <br key={key} />;
      case 'escape':
        return <React.Fragment key={key}>{(tok as Tokens.Escape).text}</React.Fragment>;
      default:
        return <React.Fragment key={key}>{'raw' in tok ? String(tok.raw) : ''}</React.Fragment>;
    }
  });
}

function CodeBlockCard({
  lang,
  code,
  onAccent,
  onCopyToast,
}: {
  lang: string;
  code: string;
  onAccent: boolean;
  onCopyToast?: (msg: string) => void;
}) {
  const [softWrap, setSoftWrap] = useState(true);
  const highlighted = useMemo(() => highlightCode(code, lang, onAccent), [code, lang, onAccent]);

  const handleCopy = () => {
    void navigator.clipboard.writeText(code);
    onCopyToast?.('已复制代码块');
  };

  return (
    <div
      className="mt-1.5 max-w-full min-w-0 rounded-lg overflow-hidden"
      style={{
        background: onAccent ? 'rgba(11, 17, 32, 0.36)' : 'var(--v-code-bg)',
        border: `1px solid ${onAccent ? 'rgba(255,255,255,0.2)' : 'var(--v-border)'}`,
      }}
    >
      <div
        className="px-2.5 py-1 flex items-center justify-between gap-2 text-[10.5px]"
        style={{
          background: onAccent ? 'rgba(0,0,0,0.2)' : 'var(--v-code-header)',
          color: onAccent ? 'rgba(255,255,255,0.82)' : 'var(--v-text-muted)',
        }}
      >
        <span className="font-mono">{lang || 'code'}</span>
        <div className="flex items-center gap-2.5">
          <button
            type="button"
            onClick={() => setSoftWrap((v) => !v)}
            className="cursor-pointer hover:underline"
          >
            {softWrap ? '单行滚动' : '自动折行'}
          </button>
          <button
            type="button"
            onClick={handleCopy}
            className="cursor-pointer hover:underline"
            style={{ color: onAccent ? '#e0f2fe' : 'var(--v-accent-text)' }}
          >
            复制代码
          </button>
        </div>
      </div>
      <pre
        className={`p-2.5 m-0 text-[12px] leading-relaxed font-mono vela-scroll ${
          softWrap ? 'wrap-code' : 'scroll-code'
        }`}
        style={{ color: onAccent ? '#f8fafc' : 'var(--v-code-text)' }}
      >
        {highlighted}
      </pre>
    </div>
  );
}

export function MarkdownView({
  source,
  onAccent = false,
  streaming = false,
  onCopyToast,
}: MarkdownViewProps) {
  const tokens = useMemo(() => {
    return marked.lexer(source || '', { gfm: true, breaks: true });
  }, [source]);

  const renderBlock = (tok: Token, idx: number, isLast: boolean): React.ReactNode => {
    const key = `blk-${idx}`;
    const caret = isLast && streaming ? <span className="stream-caret" /> : null;

    switch (tok.type) {
      case 'heading': {
        const t = tok as Tokens.Heading;
        const sizeClass =
          t.depth === 1 ? 'text-[16px]' : t.depth === 2 ? 'text-[14.5px]' : 'text-[13.5px]';
        return (
          <div key={key} className={`${sizeClass} font-semibold mb-1 break-words`}>
            {renderInlineTokens(t.tokens, onAccent, key)}
            {caret}
          </div>
        );
      }
      case 'paragraph': {
        const t = tok as Tokens.Paragraph;
        return (
          <div key={key} className="whitespace-pre-wrap break-words">
            {renderInlineTokens(t.tokens, onAccent, key)}
            {caret}
          </div>
        );
      }
      case 'text': {
        const t = tok as Tokens.Text;
        return (
          <div key={key} className="whitespace-pre-wrap break-words">
            {t.tokens ? renderInlineTokens(t.tokens, onAccent, key) : t.text}
            {caret}
          </div>
        );
      }
      case 'blockquote': {
        const t = tok as Tokens.Blockquote;
        return (
          <div
            key={key}
            className="my-1 px-2.5 py-1.5 rounded-md border-l-2 text-[12.5px] break-words space-y-1"
            style={{
              background: onAccent ? 'rgba(255,255,255,0.16)' : 'var(--v-canvas)',
              borderColor: onAccent ? '#ffffff' : 'var(--v-accent)',
              color: onAccent ? 'rgba(255,255,255,0.92)' : 'var(--v-text-sec)',
            }}
          >
            {t.tokens.map((sub, j) => renderBlock(sub, j, false))}
            {caret}
          </div>
        );
      }
      case 'list': {
        const t = tok as Tokens.List;
        return (
          <div key={key} className="my-1 space-y-0.5 pl-1">
            {t.items.map((item, j) => (
              <div key={`${key}-li-${j}`} className="flex items-start gap-1.5 min-w-0">
                <span className="shrink-0 opacity-75">
                  {t.ordered ? `${(typeof t.start === 'number' ? t.start : 1) + j}.` : '•'}
                </span>
                <div className="flex-1 min-w-0 break-words">
                  {item.tokens.map((sub, k) => renderBlock(sub, k, false))}
                </div>
              </div>
            ))}
            {caret}
          </div>
        );
      }
      case 'table': {
        const t = tok as Tokens.Table;
        return (
          <div
            key={key}
            className="my-1.5 max-w-full overflow-x-auto vela-scroll rounded-lg text-xs"
            style={{ border: `1px solid ${onAccent ? 'rgba(255,255,255,0.28)' : 'var(--v-border)'}` }}
          >
            <table className="w-full border-collapse table-auto">
              <thead>
                <tr style={{ background: onAccent ? 'rgba(255,255,255,0.15)' : 'var(--v-table-head)' }}>
                  {t.header.map((cell, ci) => (
                    <th key={ci} className="px-2.5 py-1.5 text-left font-semibold break-words whitespace-normal">
                      {renderInlineTokens(cell.tokens, onAccent, `${key}-h-${ci}`)}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {t.rows.map((row, ri) => (
                  <tr
                    key={ri}
                    style={{
                      borderTop: `1px solid ${onAccent ? 'rgba(255,255,255,0.18)' : 'var(--v-border-subtle)'}`,
                    }}
                  >
                    {row.map((cell, ci) => (
                      <td key={ci} className="px-2.5 py-1.5 break-words whitespace-normal align-top">
                        {renderInlineTokens(cell.tokens, onAccent, `${key}-r-${ri}-${ci}`)}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        );
      }
      case 'code': {
        const t = tok as Tokens.Code;
        return (
          <React.Fragment key={key}>
            <CodeBlockCard lang={t.lang || ''} code={t.text} onAccent={onAccent} onCopyToast={onCopyToast} />
            {caret}
          </React.Fragment>
        );
      }
      case 'hr':
        return (
          <hr
            key={key}
            className="my-2 border-0 h-px"
            style={{ background: onAccent ? 'rgba(255,255,255,0.3)' : 'var(--v-border)' }}
          />
        );
      case 'space':
        return null;
      default:
        return (
          <div key={key} className="whitespace-pre-wrap break-words">
            {'raw' in tok ? String(tok.raw) : ''}
            {caret}
          </div>
        );
    }
  };

  if (tokens.length === 0) {
    return (
      <div className="whitespace-pre-wrap break-words">
        {source}
        {streaming && <span className="stream-caret" />}
      </div>
    );
  }

  return (
    <div className="space-y-1 min-w-0 max-w-full overflow-hidden">
      {tokens.map((tok, i) => renderBlock(tok, i, i === tokens.length - 1))}
    </div>
  );
}
