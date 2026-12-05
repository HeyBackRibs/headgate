'use strict';

// Single source of truth for emitting the hidden findings-ledger HTML comment.
//
// SENT-002: the ledger is base64-framed by default so a `-->` (or any HTML-comment-terminating
// sequence) inside a finding field cannot truncate the comment at submit time. The reader
// (generate-findings-ledger.js) accepts both this base64 framing and the legacy raw framing, so
// older reviews keep parsing.
function renderFindingsLedgerComment(ledger) {
  const json = JSON.stringify(ledger);
  const b64 = Buffer.from(json, 'utf8').toString('base64');
  return `<!-- headgate-findings-ledger:base64:${b64} -->`;
}

// Re-frame a model-authored body that carries exactly ONE legacy raw
// `<!-- headgate-findings-ledger {json} -->` comment into the base64 framing, so a `-->` inside a
// field can't truncate it (SENT-002). No-op when the body already uses base64, has no ledger, or has
// MORE THAN ONE ledger comment (leave those for the guard/reader to reject — never silently pick).
function reframeRawLedgerToBase64(body) {
  const text = String(body || '');
  const rawMatches = [...text.matchAll(/<!--\s*headgate-findings-ledger\s+([\s\S]*?)-->/g)];
  const base64Count = (text.match(/<!--\s*headgate-findings-ledger:base64:/g) || []).length;
  if (rawMatches.length !== 1 || base64Count > 0) {
    return text;
  }
  let parsed;
  try {
    parsed = JSON.parse(rawMatches[0][1].trim());
  } catch {
    return text; // malformed JSON: leave as-is so validation fails closed downstream
  }
  return text.replace(rawMatches[0][0], renderFindingsLedgerComment(parsed));
}

module.exports = { renderFindingsLedgerComment, reframeRawLedgerToBase64 };
