.PHONY: headgatectl-fmt headgatectl-lint headgatectl-test headgatectl-parity headgatectl-check test test-js test-guard test-all demo-preflight demo-review

HEADGATECTL := cargo run --quiet --manifest-path tools/headgatectl/Cargo.toml --

headgatectl-fmt:
	@cargo fmt --manifest-path tools/headgatectl/Cargo.toml -- --check

headgatectl-lint:
	@cargo clippy --manifest-path tools/headgatectl/Cargo.toml --all-targets -- -D warnings

headgatectl-test:
	@cargo test --manifest-path tools/headgatectl/Cargo.toml

headgatectl-parity:
	@.github/headgate/tests/parity/run-parity.sh

headgatectl-check: headgatectl-fmt headgatectl-lint headgatectl-test

test-js:
	@node --test .github/headgate/scripts/*.test.js scripts/*.test.js

test-guard:
	@scripts/check-headgate-runtime-deps.test.sh
	@scripts/check-headgate-runtime-deps.sh

test-all: headgatectl-check headgatectl-parity test-js test-guard

test: test-all

demo-preflight:
	@$(HEADGATECTL) preflight --path tools/headgatectl/src/main.rs

demo-review:
	@node scripts/headgate-local-review.js --sample --dry-run
