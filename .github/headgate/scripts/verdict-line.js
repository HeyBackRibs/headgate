#!/usr/bin/env node
'use strict';

// Single source of truth for review-body verdict lines. The guard parses with this module and the
// emitters (run-fast, recovery) canonicalize with it, so the vocabulary cannot drift three ways
// again (historical state/body mismatches came from each script keeping its own regex).

// Labels accepted per event. Order matters only for canonicalization: index 0 is the canonical
// prose label written when an emitter rewrites or inserts a verdict line.
const VERDICT_LABELS = {
  APPROVE: ['Ship It', 'APPROVE'],
  REQUEST_CHANGES: [
    'Needs Work',
    'REQUEST_CHANGES',
    'Do Not Merge',
    'Changes Requested',
    'Request Changes',
  ],
  COMMENT: ['Human Review Required', 'COMMENT', 'Looks Good'],
};

const ALL_LABELS = Object.entries(VERDICT_LABELS).flatMap(([event, labels]) =>
  labels.map((label) => ({ event, label })));

// Longest-first so 'Request Changes' wins over a hypothetical shorter prefix.
ALL_LABELS.sort((a, b) => b.label.length - a.label.length);

const VERDICT_LINE = /^(#{2,4})[ \t]*Verdict:[ \t]*(.*)$/;

// Mask everything that is not VISIBLE prose — fenced code blocks AND HTML comments — so a quoted,
// example, or deliberately hidden "## Verdict:" line can never drive guard state. Both bypasses
// were demonstrated in review: a fake verdict inside `<!-- -->` (invisible on GitHub) and inside
// mismatched/unclosed fences. Length-preserving: indices on the masked copy are valid for the
// original. Fence scanning is line-based and marker-balanced (a ``` fence only closes on a ```
// line at least as long, ~~~ likewise); an unclosed fence masks through EOF. HTML comments are
// masked on the fence-masked copy (a `<!--` inside a code block is code, not a comment); an
// unterminated `<!--` masks through EOF.
function maskNonVisibleRegions(markdown) {
  const chars = markdown.split('');
  const blank = (start, stop) => {
    for (let j = start; j < stop && j < chars.length; j += 1) {
      if (chars[j] !== '\n') {
        chars[j] = ' ';
      }
    }
  };

  let offset = 0;
  let open = null;
  for (const line of markdown.split('\n')) {
    // Markdown allows fence markers indented by up to three spaces.
    const fence = line.match(/^ {0,3}(`{3,}|~{3,})/);
    if (fence) {
      const marker = fence[1][0];
      const length = fence[1].length;
      if (!open) {
        open = { marker, length, start: offset };
      } else if (marker === open.marker && length >= open.length) {
        blank(open.start, offset + line.length);
        open = null;
      }
    }
    offset += line.length + 1;
  }
  if (open) {
    blank(open.start, markdown.length);
  }

  const fenceMasked = chars.join('');
  const comment = /<!--[\s\S]*?-->/g;
  let match;
  while ((match = comment.exec(fenceMasked)) !== null) {
    blank(match.index, match.index + match[0].length);
  }
  const lastOpen = fenceMasked.lastIndexOf('<!--');
  if (lastOpen !== -1 && fenceMasked.indexOf('-->', lastOpen) === -1) {
    blank(lastOpen, markdown.length);
  }
  return chars.join('');
}

function matchLabel(rest) {
  for (const { event, label } of ALL_LABELS) {
    if (rest.startsWith(label)) {
      const after = rest.slice(label.length);
      // The label must end the line or be followed by a separator (the
      // " | Confidence: ... | Risk: ..." suffix); "Ship It Now" is not a verdict.
      if (after === '' || /^[ \t]*(\||$)/.test(after)) {
        return { event, label, suffix: after };
      }
    }
  }
  return null;
}

// First NON-FENCED parseable "## Verdict:" line wins. Returns
// { event, label, suffix, lineStart, lineEnd, heading } or null when no parseable line exists.
function parseVerdictLine(body) {
  if (typeof body !== 'string' || body.length === 0) {
    return null;
  }
  const masked = maskNonVisibleRegions(body);
  const lines = masked.split('\n');
  let offset = 0;
  for (const rawLine of lines) {
    // CRLF tolerance: parse without the trailing \r but keep it OUT of the replaceable range so
    // canonicalization preserves the original line ending.
    const cr = rawLine.endsWith('\r') ? 1 : 0;
    const maskedLine = cr ? rawLine.slice(0, -1) : rawLine;
    const match = maskedLine.match(VERDICT_LINE);
    if (match) {
      const originalLine = body.slice(offset, offset + maskedLine.length);
      const rest = originalLine.replace(VERDICT_LINE, '$2').trim();
      const found = matchLabel(rest);
      if (found) {
        return {
          event: found.event,
          label: found.label,
          suffix: found.suffix.trim(),
          heading: match[1],
          lineStart: offset,
          lineEnd: offset + maskedLine.length,
        };
      }
    }
    offset += rawLine.length + 1;
  }
  return null;
}

function canonicalLabel(event) {
  const labels = VERDICT_LABELS[String(event || '').toUpperCase()];
  if (!labels) {
    throw new Error(`unknown review event: ${event}`);
  }
  return labels[0];
}

// Rewrite the first non-fenced verdict line's label to the canonical label for `event`, keeping
// the heading depth and the " | Confidence ... | Risk ..." suffix. When the body has no parseable
// verdict line, INSERT one (legacy recovered bodies predate the verdict-line contract): after the
// "## Prior Findings Reconciliation" block when present (the protocol places reconciliation
// before the verdict), otherwise at the top.
function canonicalizeVerdictLine(body, event) {
  const label = canonicalLabel(event);
  const text = typeof body === 'string' ? body : '';
  const parsed = parseVerdictLine(text);
  if (parsed) {
    if (parsed.label === label) {
      return text;
    }
    const suffix = parsed.suffix ? ` ${parsed.suffix}` : '';
    const line = `${parsed.heading} Verdict: ${label}${suffix}`;
    return text.slice(0, parsed.lineStart) + line + text.slice(parsed.lineEnd);
  }
  const verdictLine = `## Verdict: ${label}`;
  const maskedText = maskNonVisibleRegions(text);
  const reconciliation = maskedText.indexOf('## Prior Findings Reconciliation');
  if (reconciliation !== -1) {
    // Insert after the reconciliation block: before the next "## " heading following it, or at
    // the end of the body when reconciliation is the last section.
    const nextHeading = maskedText.indexOf('\n## ', reconciliation + 1);
    if (nextHeading === -1) {
      return `${text.trimEnd()}\n\n${verdictLine}\n`;
    }
    return `${text.slice(0, nextHeading)}\n\n${verdictLine}${text.slice(nextHeading)}`;
  }
  return `${verdictLine}\n\n${text}`;
}

module.exports = {
  VERDICT_LABELS,
  parseVerdictLine,
  canonicalLabel,
  canonicalizeVerdictLine,
};
