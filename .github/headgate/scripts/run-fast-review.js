#!/usr/bin/env node
'use strict';

const fs = require('node:fs');
const {
  buildPayload,
  expectedFromEnv,
  submitReview,
} = require('./submit-review');
const {
  validateReviewSubmission,
} = require('./guard-review-submission');
const { renderFindingsLedgerComment } = require('./ledger-comment');
const { canonicalizeVerdictLine } = require('./verdict-line');
const {
  validateFindingsLedger,
} = require('./generate-findings-ledger');

const DEFAULT_FAST_MODEL_TIMEOUT_MS = 480_000;
const DEFAULT_FAST_LATENCY_SLO_MS = 115_000;
const VALID_SEVERITIES = new Set(['critical', 'high', 'medium', 'low', 'info']);
const RETRYABLE_STATUS = new Set([408, 409, 425, 429, 500, 502, 503, 504, 529]);
const MAX_RETRIES = 3; // 4 attempts total
const BASE_BACKOFF_MS = 500;
const MAX_RETRY_DELAY_MS = 20_000;
const SYSTEM_PROMPT = 'You are HeadGate, a precise code review agent. Return strict structured markdown only.';

const SUPPORTED_PROVIDERS = new Set(['xai', 'anthropic', 'openai-compatible']);
const DEFAULT_MODELS = {
  xai: 'grok-4.7',
  anthropic: 'claude-sonnet-4-6',
  'openai-compatible': 'gpt-5.4',
};

function defaultSleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

// Parse a Retry-After header (delta-seconds or HTTP-date). Returns a non-negative ms delay capped
// at MAX_RETRY_DELAY_MS, or null when absent/invalid/past.
function retryAfterMs(headerValue, now = Date.now) {
  if (!headerValue) {
    return null;
  }
  const seconds = Number(headerValue);
  if (Number.isFinite(seconds) && seconds >= 0) {
    return Math.min(seconds * 1000, MAX_RETRY_DELAY_MS);
  }
  const when = Date.parse(headerValue);
  if (Number.isFinite(when)) {
    const delta = when - now();
    if (delta > 0) {
      return Math.min(delta, MAX_RETRY_DELAY_MS);
    }
  }
  return null;
}

function backoffMs(attempt) {
  const capped = Math.min(BASE_BACKOFF_MS * 2 ** attempt, MAX_RETRY_DELAY_MS);
  return Math.floor(Math.random() * capped); // full jitter, always non-negative
}

function availabilityError(message) {
  const error = new Error(message);
  error.availability = true;
  return error;
}

function requiredEnv(name, env = process.env) {
  const value = env[name];
  if (!value) {
    throw new Error(`${name} is required`);
  }
  return value;
}

function normalizeProvider(raw) {
  const normalized = String(raw || '').trim().toLowerCase();
  if (!SUPPORTED_PROVIDERS.has(normalized)) {
    throw new Error(`Unsupported provider ${JSON.stringify(raw)}; expected xai, anthropic, or openai-compatible`);
  }
  return normalized;
}

function resolveProvider(options = {}, env = process.env) {
  const explicit = options.provider || env.HEADGATE_PROVIDER;
  if (explicit && String(explicit).trim() !== '') {
    return normalizeProvider(explicit);
  }
  const modelHint = String(
    options.model || env.HEADGATE_MODEL || env.ANTHROPIC_MODEL || '',
  ).trim().toLowerCase();
  if (modelHint.startsWith('grok-')) {
    return 'xai';
  }
  if (modelHint.startsWith('claude-')) {
    return 'anthropic';
  }
  if (env.XAI_API_KEY || env.HEADGATE_XAI_API_KEY) {
    return 'xai';
  }
  if (env.ANTHROPIC_API_KEY || env.HEADGATE_ANTHROPIC_API_KEY) {
    return 'anthropic';
  }
  if (env.OPENAI_API_KEY || env.HEADGATE_OPENAI_API_KEY || env.HEADGATE_API_KEY) {
    return 'openai-compatible';
  }
  return 'anthropic';
}

function resolveApiKey(provider, options = {}, env = process.env) {
  if (options.apiKey) {
    return options.apiKey;
  }
  if (provider === 'xai') {
    const key = env.XAI_API_KEY || env.HEADGATE_XAI_API_KEY;
    if (!key) {
      throw new Error('XAI_API_KEY (or HEADGATE_XAI_API_KEY) is required for xai provider');
    }
    return key;
  }
  if (provider === 'openai-compatible') {
    const key = env.OPENAI_API_KEY || env.HEADGATE_OPENAI_API_KEY || env.HEADGATE_API_KEY;
    if (!key) {
      throw new Error('OPENAI_API_KEY (or HEADGATE_OPENAI_API_KEY / HEADGATE_API_KEY) is required for openai-compatible provider');
    }
    return key;
  }
  return env.ANTHROPIC_API_KEY || env.HEADGATE_ANTHROPIC_API_KEY || requiredEnv('ANTHROPIC_API_KEY', env);
}

function stripFences(text) {
  const raw = String(text || '').trim();
  const match = raw.match(/^```(?:markdown|md)?\s*([\s\S]*?)```$/);
  return match ? match[1].trim() : raw;
}

function requireField(fields, name, findingId) {
  const value = fields[name];
  if (!value || value.trim() === '') {
    throw new Error(`fast finding ${findingId} is missing ${name}`);
  }
  return value.trim();
}

function parsePositiveLine(value, findingId) {
  const line = Number(value);
  if (!Number.isInteger(line) || line <= 0) {
    throw new Error(`fast finding ${findingId} has invalid line ${JSON.stringify(value)}`);
  }
  return line;
}

function normalizeSeverity(value, findingId) {
  const severity = String(value || '').trim().toLowerCase();
  if (!VALID_SEVERITIES.has(severity)) {
    throw new Error(`fast finding ${findingId} has invalid severity ${JSON.stringify(value)}`);
  }
  return severity;
}

function parseFindingFields(section, findingId) {
  const fields = {};
  let current = null;

  for (const line of section.split('\n')) {
    const match = line.match(
      /^\s*[-*]\s*(Path|Line|Severity|Category|Evidence|Consequence|Fix)\s*:\s*(.*)$/i,
    );
    if (match) {
      current = match[1].toLowerCase();
      fields[current] = match[2].trim();
      continue;
    }
    if (current && /^\s{2,}\S/.test(line)) {
      fields[current] = `${fields[current]}\n${line.trim()}`.trim();
    }
  }

  const path = requireField(fields, 'path', findingId);
  const line = parsePositiveLine(requireField(fields, 'line', findingId), findingId);
  const severity = normalizeSeverity(requireField(fields, 'severity', findingId), findingId);
  const category = requireField(fields, 'category', findingId).toLowerCase();
  const evidence = requireField(fields, 'evidence', findingId);
  const consequence = requireField(fields, 'consequence', findingId);
  const fix = requireField(fields, 'fix', findingId);

  return {
    id: findingId,
    category,
    severity,
    confidence: 'medium',
    source_detector: 'fast-structured-markdown',
    location: {
      path,
      start_line: line,
      end_line: line,
    },
    evidence: `${evidence} Consequence: ${consequence}`,
    suggested_fix: fix,
    suggestion: {
      applicability: 'non_committable_guidance',
      state: 'withheld',
      accepted: null,
    },
    duplicate_group: null,
    publish_decision: 'summary',
  };
}

// Blank the contents of paired ``` code fences with spaces (preserving newlines + total length) so
// heading detection ignores `## Finding`-like lines that appear INSIDE a finding's Evidence/Fix
// code blocks. Length is preserved so match indices line up with the original markdown, which we
// slice for the section body (so fenced field content is never lost).
function maskFencedRegions(markdown) {
  const chars = markdown.split('');
  const fence = /```/g;
  const fences = [];
  let m;
  while ((m = fence.exec(markdown)) !== null) {
    fences.push(m.index);
  }
  for (let i = 0; i + 1 < fences.length; i += 2) {
    const end = fences[i + 1] + 3;
    for (let j = fences[i]; j < end && j < chars.length; j += 1) {
      if (chars[j] !== '\n') chars[j] = ' ';
    }
  }
  return chars.join('');
}

function findingSections(markdown) {
  // Tolerate heading-depth (## .. ####) and a trailing punctuation char (cosmetic drift);
  // detect over the fence-masked copy but slice section bodies from the ORIGINAL markdown.
  const masked = maskFencedRegions(markdown);
  const heading = /^#{2,4}[ \t]+Finding[ \t]+([A-Za-z0-9_-]+)[ \t]*[:.!-]?[ \t]*$/gm;
  const matches = [...masked.matchAll(heading)];
  return matches.map((match, index) => {
    const start = match.index + match[0].length;
    const end = matches[index + 1]?.index ?? markdown.length;
    return {
      id: match[1],
      body: markdown.slice(start, end),
    };
  });
}

function parseVerdict(markdown) {
  const match = markdown.match(/^#{2,4}\s*Verdict:\s*(APPROVE|REQUEST_CHANGES|COMMENT|Ship It|Needs Work|Human Review Required)\b/im);
  if (!match) {
    throw new Error('fast review output is missing strict verdict header');
  }
  return match[1].toLowerCase();
}

function eventFromStructuredVerdict(verdict, findingCount, riskTier) {
  if (findingCount > 0) {
    return 'REQUEST_CHANGES';
  }
  if (verdict === 'request_changes' || verdict === 'needs work') {
    throw new Error('fast review requested changes without structured findings');
  }
  const normalizedRisk = String(riskTier || 'unclassified').trim().toUpperCase();
  if (normalizedRisk === 'R3' || normalizedRisk === 'UNCLASSIFIED') {
    return 'COMMENT';
  }
  if (verdict === 'comment' || verdict === 'human review required') {
    return 'COMMENT';
  }
  return 'APPROVE';
}

function buildLedger(expected, findings) {
  const ledger = {
    schema_version: 1,
    repository: expected.repository,
    pr_number: Number(expected.prNumber),
    head_sha: expected.headSha,
    findings,
  };
  const validated = validateFindingsLedger(ledger, expected);
  if (!validated.ok) {
    throw new Error(`fast structured findings produced invalid ledger: ${validated.warning}`);
  }
  return validated.value;
}

function parseFastReviewMarkdown(text, expected, riskTier) {
  const markdown = stripFences(text);
  if (/headgate-findings-ledger/.test(markdown)) {
    throw new Error('fast review output must be structured markdown, not a hidden JSON ledger');
  }

  const verdict = parseVerdict(markdown);
  const sections = findingSections(markdown);
  const noFindings = /^## Findings\s*$(?:[\s\S]*?)\bNo findings\./im.test(markdown)
    || /^## Findings\s*$(?:[\s\S]*?)\bNo findings\b/im.test(markdown);

  if (sections.length === 0 && !noFindings) {
    throw new Error('fast review output must include ## Findings with "No findings." or structured findings');
  }

  const seen = new Set();
  const findings = sections.map(({ id, body }) => {
    if (seen.has(id)) {
      throw new Error(`duplicate fast finding id ${id}`);
    }
    seen.add(id);
    return parseFindingFields(body, id);
  });

  const event = eventFromStructuredVerdict(verdict, findings.length, riskTier);
  const ledger = buildLedger(expected, findings);
  // The event can be FORCED away from the model's verdict (findings => REQUEST_CHANGES,
  // R3/unclassified clean => COMMENT). Canonicalize the body's verdict line to the final event so
  // the posted state never contradicts the body (verdict/state mismatch class) and the submission
  // guard's verdict<->event check passes.
  const body = [
    canonicalizeVerdictLine(markdown.trim(), event),
    '',
    renderFindingsLedgerComment(ledger),
  ].join('\n');

  return { event, body, ledger };
}

function buildPrompt({ expected, context, riskTier }) {
  return `Review PR #${expected.prNumber} in ${expected.repository} at ${expected.headSha}.
Risk tier: ${riskTier || 'unclassified'}.

Use only the review context below. Focus on material correctness, security,
concurrency, and missing-test risks. Include prior HeadGate reconciliation when
present. Omit low-signal style inventory.
If the context carries Behavior-Parity or Sibling-Parity lens sections, answer their
questions; lifecycle restructures need runtime tracing, not static reachability.
Never assert test adequacy unless the Test Wiring section says wired; NOT-wired new
tests are a missing_tests finding.

Return strict structured markdown only. Do not wrap it in JSON and do not include
a headgate-findings-ledger comment. HeadGate code will build the hidden ledger
from your structured markdown.

For a clean review, use exactly this structure:

## Verdict: APPROVE

## Findings

No findings.

For a review with findings, use exactly this structure for each finding:

## Verdict: REQUEST_CHANGES

## Finding FAST-001
- Path: path/to/file.ext
- Line: 42
- Severity: critical|high|medium|low|info
- Category: correctness|security|concurrency|missing_tests|quality
- Evidence: Concrete excerpt from the diff or traced code.
- Consequence: Concrete runtime or review consequence.
- Fix: Concrete edit the author can apply.

Use ## Verdict: COMMENT only for clean R3 or unclassified governance reviews.
Malformed output fails closed, so do not omit any required finding field.

Review context:
${context}`;
}

async function fetchWithTimeout(url, init, timeoutMs, fetchImpl) {
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), timeoutMs);
  try {
    const response = await fetchImpl(url, { ...init, signal: controller.signal });
    const body = await response.text();
    return {
      ok: response.ok,
      status: response.status,
      body,
      getHeader: (n) => response.headers && response.headers.get && response.headers.get(n),
    };
  } finally {
    clearTimeout(timeout);
  }
}

// Calls a provider adapter with bounded retry/backoff. Retries on RETRYABLE_STATUS and transient
// network/AbortError up to MAX_RETRIES (4 attempts total). Non-retryable 4xx fail immediately.
// Exhausted retries throw an availability error (-> degraded mode). Truncation errors fail closed
// immediately (NOT availability).
async function executeWithRetries({
  providerLabel,
  attemptFn,
  extractText,
  timeoutMs = DEFAULT_FAST_MODEL_TIMEOUT_MS,
  fetchImpl = fetch,
  sleep = defaultSleep,
  maxRetries = MAX_RETRIES,
}) {
  let lastDetail = '';
  for (let attempt = 0; attempt <= maxRetries; attempt += 1) {
    const remaining = maxRetries - attempt;
    let result;
    try {
      result = await attemptFn({ timeoutMs, fetchImpl });
    } catch (error) {
      lastDetail = error && error.name === 'AbortError' ? 'request timed out' : `network error: ${error && error.message}`;
      if (remaining > 0) {
        await sleep(backoffMs(attempt));
        continue;
      }
      throw availabilityError(`${providerLabel} API unreachable after ${attempt + 1} attempts (${lastDetail})`);
    }

    if (!result.ok) {
      lastDetail = `status ${result.status}: ${String(result.body).slice(0, 300)}`;
      if (RETRYABLE_STATUS.has(result.status) && remaining > 0) {
        const delay = retryAfterMs(result.getHeader('retry-after'));
        await sleep(delay == null ? backoffMs(attempt) : delay);
        continue;
      }
      if (RETRYABLE_STATUS.has(result.status)) {
        throw availabilityError(`${providerLabel} API unavailable after ${attempt + 1} attempts (${lastDetail})`);
      }
      // Non-retryable (e.g. 400/401/403/404/422): fail closed immediately, not availability.
      throw new Error(`${providerLabel} API failed ${result.status}: ${String(result.body).slice(0, 500)}`);
    }

    const parsed = JSON.parse(result.body);
    return extractText(parsed);
  }
  throw availabilityError(`${providerLabel} API unreachable (${lastDetail})`);
}

function extractXaiText(parsed) {
  if (parsed.status === 'incomplete') {
    const reason = parsed.incomplete_details && parsed.incomplete_details.reason
      ? `: ${parsed.incomplete_details.reason}`
      : '';
    throw new Error(`xAI response truncated (status=incomplete${reason}); review is incomplete`);
  }
  const parts = [];
  for (const item of parsed.output || []) {
    for (const part of item.content || []) {
      if (part && part.type === 'output_text' && typeof part.text === 'string') {
        parts.push(part.text);
      }
    }
  }
  if (parts.length > 0) {
    return parts.join('\n').trim();
  }
  if (typeof parsed.output_text === 'string') {
    return parsed.output_text.trim();
  }
  return '';
}

async function callXai({
  apiKey,
  model = DEFAULT_MODELS.xai,
  prompt,
  timeoutMs = DEFAULT_FAST_MODEL_TIMEOUT_MS,
  fetchImpl = fetch,
  sleep = defaultSleep,
  maxRetries = MAX_RETRIES,
  baseUrl,
  store,
  env = process.env,
}) {
  const root = String(baseUrl || env.XAI_BASE_URL || 'https://api.x.ai/v1').replace(/\/+$/, '');
  const storeValue = typeof store === 'boolean' ? store : env.HEADGATE_XAI_STORE === 'true';
  return executeWithRetries({
    providerLabel: 'xAI',
    timeoutMs,
    fetchImpl,
    sleep,
    maxRetries,
    attemptFn: ({ timeoutMs: ms, fetchImpl: f }) => fetchWithTimeout(
      `${root}/responses`,
      {
        method: 'POST',
        headers: {
          Authorization: `Bearer ${apiKey}`,
          'Content-Type': 'application/json',
        },
        body: JSON.stringify({
          model,
          input: [
            { role: 'system', content: SYSTEM_PROMPT },
            { role: 'user', content: prompt },
          ],
          max_output_tokens: 4096,
          temperature: 0,
          store: storeValue,
        }),
      },
      ms,
      f,
    ),
    extractText: extractXaiText,
  });
}

async function callAnthropic({
  apiKey,
  model = DEFAULT_MODELS.anthropic,
  prompt,
  timeoutMs = DEFAULT_FAST_MODEL_TIMEOUT_MS,
  fetchImpl = fetch,
  sleep = defaultSleep,
  maxRetries = MAX_RETRIES,
  baseUrl,
  env = process.env,
}) {
  const root = String(baseUrl || env.ANTHROPIC_BASE_URL || 'https://api.anthropic.com').replace(/\/+$/, '');
  return executeWithRetries({
    providerLabel: 'Anthropic',
    timeoutMs,
    fetchImpl,
    sleep,
    maxRetries,
    attemptFn: ({ timeoutMs: ms, fetchImpl: f }) => fetchWithTimeout(
      `${root}/v1/messages`,
      {
        method: 'POST',
        headers: {
          'anthropic-version': '2023-06-01',
          'x-api-key': apiKey,
          'content-type': 'application/json',
        },
        body: JSON.stringify({
          model,
          max_tokens: 4096,
          temperature: 0,
          system: SYSTEM_PROMPT,
          messages: [{ role: 'user', content: prompt }],
        }),
      },
      ms,
      f,
    ),
    extractText: (parsed) => {
      if (parsed.stop_reason === 'max_tokens') {
        throw new Error('Anthropic response truncated (stop_reason=max_tokens); review is incomplete');
      }
      return (parsed.content || [])
        .filter((item) => item.type === 'text')
        .map((item) => item.text)
        .join('\n')
        .trim();
    },
  });
}

async function callOpenAICompatible({
  apiKey,
  model = DEFAULT_MODELS['openai-compatible'],
  prompt,
  timeoutMs = DEFAULT_FAST_MODEL_TIMEOUT_MS,
  fetchImpl = fetch,
  sleep = defaultSleep,
  maxRetries = MAX_RETRIES,
  baseUrl,
  env = process.env,
}) {
  const root = String(
    baseUrl || env.HEADGATE_OPENAI_BASE_URL || env.OPENAI_BASE_URL || 'https://api.openai.com/v1',
  ).replace(/\/+$/, '');
  return executeWithRetries({
    providerLabel: 'OpenAI-compatible',
    timeoutMs,
    fetchImpl,
    sleep,
    maxRetries,
    attemptFn: ({ timeoutMs: ms, fetchImpl: f }) => fetchWithTimeout(
      `${root}/chat/completions`,
      {
        method: 'POST',
        headers: {
          Authorization: `Bearer ${apiKey}`,
          'Content-Type': 'application/json',
        },
        body: JSON.stringify({
          model,
          max_tokens: 4096,
          temperature: 0,
          messages: [
            { role: 'system', content: SYSTEM_PROMPT },
            { role: 'user', content: prompt },
          ],
        }),
      },
      ms,
      f,
    ),
    extractText: (parsed) => {
      const choice = (parsed.choices || [])[0];
      if (choice && choice.finish_reason === 'length') {
        throw new Error('OpenAI-compatible response truncated (finish_reason=length); review is incomplete');
      }
      const content = choice && choice.message ? choice.message.content : '';
      if (Array.isArray(content)) {
        return content
          .filter((item) => item && item.type === 'text' && typeof item.text === 'string')
          .map((item) => item.text)
          .join('\n')
          .trim();
      }
      return String(content || '').trim();
    },
  });
}

async function callProvider(params) {
  const provider = normalizeProvider(params.provider);
  if (provider === 'xai') {
    return callXai(params);
  }
  if (provider === 'openai-compatible') {
    return callOpenAICompatible(params);
  }
  return callAnthropic(params);
}

// Degraded-mode body: fail closed with a clear, actionable REQUEST_CHANGES so an API outage does
// not silently let a PR merge unreviewed. Built manually (emptyFindingsBody throws for
// REQUEST_CHANGES). Carries a valid empty findings ledger so the submission guard accepts it.
function degradedBody(expected, env = process.env) {
  const riskTier = env.RISK_TIER || 'unclassified';
  const ledger = {
    schema_version: 1,
    repository: expected.repository,
    pr_number: Number(expected.prNumber),
    head_sha: expected.headSha,
    findings: [],
  };
  return [
    `## Verdict: Needs Work | Confidence: LOW | Risk: ${riskTier}`,
    '',
    'HeadGate could not complete this review: the review model was unreachable after retries (degraded).',
    'This is a fail-closed placeholder, not a finding. Re-run HeadGate when the API recovers, or obtain manual human review / use the documented override.',
    '',
    renderFindingsLedgerComment(ledger),
  ].join('\n');
}

function warnOnLatency(elapsedMs, sloMs, log = console.warn) {
  if (!Number.isFinite(sloMs) || sloMs <= 0 || elapsedMs <= sloMs) {
    return false;
  }
  log(`::warning::HeadGate fast review latency SLO missed: ${elapsedMs}ms > ${sloMs}ms`);
  return true;
}

function numberFromEnv(value, fallback) {
  const parsed = Number(value);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : fallback;
}

async function run(options = {}) {
  const env = options.env || process.env;
  const expected = options.expected || expectedFromEnv();
  const contextPath = options.contextPath || env.REVIEW_CONTEXT || 'review_context.md';
  const context = options.context || fs.readFileSync(contextPath, 'utf8');
  const provider = resolveProvider(options, env);
  const model = options.model
    || env.HEADGATE_MODEL
    || (provider === 'anthropic' ? env.ANTHROPIC_MODEL : '')
    || DEFAULT_MODELS[provider];
  const apiKey = resolveApiKey(provider, options, env);
  const prompt = buildPrompt({ expected, context, riskTier: env.RISK_TIER });
  const now = options.now || Date.now;
  const startedAt = now();
  const submit = options.submitReview || submitReview;
  let text;
  try {
    text = await callProvider({
      provider,
      apiKey,
      model,
      prompt,
      timeoutMs: numberFromEnv(env.HEADGATE_FAST_MODEL_TIMEOUT_MS, DEFAULT_FAST_MODEL_TIMEOUT_MS),
      fetchImpl: options.fetchImpl || fetch,
      sleep: options.sleep,
      baseUrl: options.baseUrl,
      store: options.store,
      env,
    });
  } catch (error) {
    // Degraded mode: only for genuine API unavailability (exhausted retries / network). Everything
    // else (truncation, parse, env) falls through to the caller and fails closed as before.
    if (!error || error.availability !== true) {
      throw error;
    }
    const payload = buildPayload({ event: 'REQUEST_CHANGES', bodyStdin: degradedBody(expected, env) }, expected);
    validateReviewSubmission(payload, expected, env);
    submit(expected.repository, expected.prNumber, payload);
    console.log(`::warning::HeadGate fast review degraded (${provider} unreachable): submitted REQUEST_CHANGES, human review required. ${error.message}`);
    return payload;
  }
  warnOnLatency(
    now() - startedAt,
    numberFromEnv(env.HEADGATE_FAST_LATENCY_SLO_MS, DEFAULT_FAST_LATENCY_SLO_MS),
    options.logWarning || console.warn,
  );
  const result = parseFastReviewMarkdown(text, expected, env.RISK_TIER);
  const payload = buildPayload({
    event: result.event,
    bodyStdin: result.body,
  }, expected);
  validateReviewSubmission(payload, expected, env);
  submit(expected.repository, expected.prNumber, payload);
  console.log(`::notice::HeadGate fast review (${provider}/${model}) submitted ${payload.event}`);
  return payload;
}

if (require.main === module) {
  run().catch((error) => {
    console.error(`::error::HeadGate fast review failed: ${error.message}`);
    process.exit(65);
  });
}

module.exports = {
  DEFAULT_MODELS,
  SUPPORTED_PROVIDERS,
  stripFences,
  parseFastReviewMarkdown,
  buildPrompt,
  resolveProvider,
  resolveApiKey,
  callProvider,
  callXai,
  callAnthropic,
  callOpenAICompatible,
  warnOnLatency,
  run,
  degradedBody,
  retryAfterMs,
  RETRYABLE_STATUS,
};
