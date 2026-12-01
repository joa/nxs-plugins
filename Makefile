# nxs-plugins: build, test and pack every plugin in plugins/.
#
# Recipes only call `cargo` and `node`, so they behave the same under bash, PowerShell
# and cmd.exe.

PLUGINS := $(notdir $(wildcard plugins/*))
WASM_TARGET := wasm32-unknown-unknown

# The test host comes with the nxs-plugin agent skill. Override if it lives elsewhere.
NXS_SKILL ?= $(HOME)/.claude/skills/nxs-plugin
# Plugin for `make host`.
PLUGIN ?= sine

.DEFAULT_GOAL := build
.PHONY: build wasm pack validate test test-native test-plugins lint fmt check host new clean help apu-reference

help: ## Show this help
	@node -e "for (const l of require('fs').readFileSync('Makefile','utf8').split('\n')) { const m = l.match(/^([a-z-]+):.*## (.*)/); if (m) console.log(m[1].padEnd(14), m[2]) }"

build: pack validate ## Build, pack and validate every plugin into dist/

wasm: ## Compile every plugin to wasm (release; debug builds fail upload)
	cargo build --release --target $(WASM_TARGET)

pack: wasm ## Pack dist/<plugin>.fmx files
	node scripts/pack.mjs

validate: pack ## Check dist/*.fmx against the common upload rules
	node scripts/vendor/validate.mjs $(wildcard dist/*.fmx)

test: test-native test-plugins ## Run every test, then print the measured budgets
	node -e "const fs=require('fs'),d='target/budgets';if(fs.existsSync(d))for(const f of fs.readdirSync(d).sort())process.stdout.write(fs.readFileSync(d+'/'+f,'utf8'))"

test-native: ## Unit tests of the Rust crates, on this machine
	cargo test --workspace

test-plugins: build ## End-to-end tests of the packed plugins (plugins/*/test.mjs)
	node --test --test-concurrency=1 $(wildcard plugins/*/test.mjs) scripts/determinism.test.mjs

lint: ## Formatting and clippy, as CI runs them
	cargo fmt --all --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo clippy --release --target $(WASM_TARGET) --workspace -- -D warnings

fmt: ## Format all Rust code
	cargo fmt --all

check: lint test ## Everything CI checks

host: build ## Open a plugin in the test host: make host PLUGIN=sine
	node $(NXS_SKILL)/scripts/host.mjs dist/$(PLUGIN).fmx

apu-reference: ## Re-measure Caticom's reference APU into tests/reference.json (downloads it into target/; needs clang++)
	cargo test -p nxs-caticom --test reference -- --ignored write_logs
	node tools/apu-reference/run.mjs
	cargo test -p nxs-caticom --test reference -- --ignored measure_reference

new: ## Scaffold a new plugin: make new NAME=my-plugin
	node scripts/new-plugin.mjs $(NAME)

clean: ## Remove build output
	cargo clean
	node -e "require('fs').rmSync('dist', { recursive: true, force: true })"
