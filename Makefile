.PHONY: version-bump-patch version-bump-minor version-bump-major version-sync version-tag release version docs-gen docs-dev

# Get current version from Cargo.toml (package version only)
CURRENT_VERSION := $(shell grep -E '^version\s*=' Cargo.toml | head -1 | cut -d'"' -f2)

# Version bump targets
version-bump-patch:
	@echo "🔢 Bumping patch version..."
	@cargo install cargo-edit 2>/dev/null || true
	@cargo set-version --bump patch
	@$(MAKE) version-sync
	@NEW_VERSION=$$(grep -E '^version\s*=' Cargo.toml | head -1 | cut -d'"' -f2) && echo "✅ Version bumped to $$NEW_VERSION"

version-bump-minor:
	@echo "🔢 Bumping minor version..."
	@cargo install cargo-edit 2>/dev/null || true
	@cargo set-version --bump minor
	@$(MAKE) version-sync
	@NEW_VERSION=$$(grep -E '^version\s*=' Cargo.toml | head -1 | cut -d'"' -f2) && echo "✅ Version bumped to $$NEW_VERSION"

version-bump-major:
	@echo "🔢 Bumping major version..."
	@cargo install cargo-edit 2>/dev/null || true
	@cargo set-version --bump major
	@$(MAKE) version-sync
	@NEW_VERSION=$$(grep -E '^version\s*=' Cargo.toml | head -1 | cut -d'"' -f2) && echo "✅ Version bumped to $$NEW_VERSION"

# Sync version without bumping
version-sync:
	@echo "🔄 Syncing version to frontend and docs-site..."
	@cargo build --quiet
	@cd frontend && npm install --package-lock-only --silent
	@cd docs-site && npm install --package-lock-only --silent
	@echo "✅ Version synchronized"

# Generate OpenAPI spec for main and the current version tag, then snapshot as a Docusaurus version
docs-gen:
	@echo "📝 Generating OpenAPI specs..."
	@VERSION=$$(grep -E '^version\s*=' Cargo.toml | head -1 | cut -d'"' -f2) && \
	cargo build --bin generate_openapi --features openapi-gen -q && \
	mkdir -p docs/openapi && \
	OPENAPI_VERSION=main ./target/debug/generate_openapi > docs/openapi/main.json && \
	echo "✅ Generated docs/openapi/main.json (version: main)" && \
	./target/debug/generate_openapi > docs/openapi/v$$VERSION.json && \
	echo "✅ Generated docs/openapi/v$$VERSION.json (version: $$VERSION)" && \
	cp docs-site/docs/rushomon-url-shortener-api.info.mdx /tmp/rushomon-url-shortener-api.info.mdx.bak && \
	cd docs-site && \
	npm run clean-api-docs && npm run gen-api-docs && \
	cp /tmp/rushomon-url-shortener-api.info.mdx.bak docs/rushomon-url-shortener-api.info.mdx && \
	echo "✅ Regenerated MDX from main.json (rushomon-url-shortener-api.info.mdx preserved)" && \
	npx docusaurus docs:version $$VERSION && \
	echo "✅ Docusaurus version $$VERSION created (versioned_docs/version-$$VERSION/)" && \
	perl -0777 -i -pe 's/:::warning Unreleased \/ main branch[:::\n\s]+::://g' versioned_docs/version-$$VERSION/rushomon-url-shortener-api.info.mdx && \
	echo "✅ Removed Unreleased warning from versioned rushomon-url-shortener-api.info.mdx"

# Regenerate API docs from main OpenAPI spec without touching hand-crafted rushomon-url-shortener-api.info.mdx
docs-dev:
	@echo "📝 Regenerating development API docs..."
	@cp docs-site/docs/rushomon-url-shortener-api.info.mdx /tmp/rushomon-url-shortener-api.info.mdx.bak && \
	cargo build --bin generate_openapi --features openapi-gen -q && \
	mkdir -p docs/openapi && \
	OPENAPI_VERSION=main ./target/debug/generate_openapi > docs/openapi/main.json && \
	echo "✅ Generated docs/openapi/main.json" && \
	cd docs-site && \
	npm run clean-api-docs && npm run gen-api-docs && \
	cp /tmp/rushomon-url-shortener-api.info.mdx.bak docs/rushomon-url-shortener-api.info.mdx && \
	echo "✅ Regenerated MDX from main.json (rushomon-url-shortener-api.info.mdx preserved)"

# Create git tag for current version (reads version at runtime)
version-tag: docs-gen
	@VERSION=$$(grep -E '^version\s*=' Cargo.toml | head -1 | cut -d'"' -f2) && \
	echo "🏷️  Creating git tag for v$$VERSION..." && \
	git add Cargo.toml Cargo.lock \
		frontend/package.json frontend/package-lock.json \
		docs-site/package.json docs-site/package-lock.json \
		docs/openapi/v$$VERSION.json \
		docs-site/versions.json \
		docs-site/versioned_docs/version-$$VERSION \
		docs-site/versioned_sidebars/version-$$VERSION-sidebars.json && \
	git commit -m "Bump version to v$$VERSION" && \
	git tag -a "v$$VERSION" -m "Release v$$VERSION" && \
	echo "✅ Tag v$$VERSION created. Run 'git push origin v$$VERSION' to push."

# Full release process (pattern rule for patch/minor/major)
release-%: version-bump-% version-tag
	#@$(MAKE) version-tag
	@NEW_VERSION=$$(grep -E '^version\s*=' Cargo.toml | head -1 | cut -d'"' -f2) && \
	echo "🚀 Release v$$NEW_VERSION ready!" && \
	echo "📝 Run 'git push origin main && git push origin --tags' to complete release."

# Show current version
version:
	@echo "Current version: $(CURRENT_VERSION)"

# Help
help:
	@echo "📦 Version Management Targets:"
	@echo "  make release-patch   - Bump patch version (0.6.3 → 0.6.4) and create git tag"
	@echo "  make release-minor   - Bump minor version (0.6.3 → 0.7.0) and create git tag"
	@echo "  make release-major   - Bump major version (0.6.3 → 1.0.0) and create git tag"
	@echo "  make version         - Show current version"
	@echo ""
	@echo "🔧 Low-level targets:"
	@echo "  make version-sync    - Sync version from Cargo.toml to frontend"
	@echo "  make version-tag     - Create git tag for current version"
	@echo "  make docs-gen        - Generate OpenAPI specs (main.json + vX.Y.Z.json) and create Docusaurus version"
	@echo "  make docs-dev        - Regenerate API endpoint docs from main OpenAPI spec (preserves rushomon-url-shortener-api.info.mdx)"
