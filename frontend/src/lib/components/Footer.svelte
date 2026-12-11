<script lang="ts">
  import { PUBLIC_VITE_DOCS_URL } from "$app/env/public";

  const DOCS_URL =
    PUBLIC_VITE_DOCS_URL || "https://github.com/piffio/rushomon/";
</script>

<footer class="bg-gray-50 border-t border-gray-200 mt-auto">
  <div class="container mx-auto px-4 py-8">
    <div class="grid grid-cols-1 md:grid-cols-5 gap-8">
      <!-- Branding Section -->
      <div class="col-span-1">
        <div class="flex items-center gap-2 mb-4">
          <div
            class="w-8 h-8 bg-gradient-to-br from-orange-500 to-orange-600 rounded-lg flex items-center justify-center"
          >
            <span class="text-white font-bold text-sm">R</span>
          </div>
          <span class="text-xl font-bold text-gray-900">Rushomon</span>
        </div>
        <p class="text-sm text-gray-600">Self-hosted URL shortener.</p>
      </div>

      <!-- Product Links -->
      <div>
        <h3 class="font-semibold text-gray-900 mb-3">Product</h3>
        <ul class="space-y-2 text-sm">
          <li>
            <a
              href="/#features"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >Features</a
            >
          </li>
          <li>
            <a
              href={DOCS_URL}
              target="_blank"
              rel="noopener noreferrer"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >Documentation</a
            >
          </li>
          <li>
            <a
              href="https://github.com/piffio/rushomon/blob/main/docs/SELF_HOSTING.md"
              target="_blank"
              rel="noopener noreferrer"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >Self-Hosting Guide</a
            >
          </li>
        </ul>
      </div>

      <!-- Resources Links -->
      <div>
        <h3 class="font-semibold text-gray-900 mb-3">Resources</h3>
        <ul class="space-y-2 text-sm">
          <li>
            <a
              href="/alternatives/bitly"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >Bitly Alternative</a
            >
          </li>
          <li>
            <a
              href="/alternatives/dub"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >Dub Alternative</a
            >
          </li>
          <li>
            <a
              href="/alternatives/short-io"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >Short.io Alternative</a
            >
          </li>
          <li>
            <a
              href="/use-cases/self-hosted"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >Self-Hosted URL Shortener</a
            >
          </li>
          <li>
            <a
              href="/use-cases/open-source"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >Open Source URL Shortener</a
            >
          </li>
          <li>
            <a
              href="/use-cases/teams"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >URL Shortener for Teams</a
            >
          </li>
        </ul>
      </div>

      <!-- Community Links -->
      <div>
        <h3 class="font-semibold text-gray-900 mb-3">Community</h3>
        <ul class="space-y-2 text-sm">
          <li>
            <a
              href="https://github.com/piffio/rushomon"
              target="_blank"
              rel="noopener noreferrer"
              class="text-gray-600 hover:text-orange-600 transition-colors flex items-center gap-2"
            >
              <svg class="w-5 h-5" fill="currentColor" viewBox="0 0 24 24">
                <path
                  d="M12 0c-6.626 0-12 5.373-12 12 0 5.302 3.438 9.8 8.207 11.387.599.111.793-.261.793-.577v-2.234c-3.338.726-4.033-1.416-4.033-1.416-.546-1.387-1.333-1.756-1.333-1.756-1.089-.745.083-.729.083-.729 1.205.084 1.839 1.237 1.839 1.237 1.07 1.834 2.807 1.304 3.492.997.107-.775.418-1.305.762-1.604-2.665-.305-5.467-1.334-5.467-5.931 0-1.311.469-2.381 1.236-3.221-.124-.303-.535-1.524.117-3.176 0 0 1.008-.322 3.301 1.23.957-.266 1.983-.399 3.003-.404 1.02.005 2.047.138 3.006.404 2.291-1.552 3.297-1.23 3.297-1.23.653 1.653.242 2.874.118 3.176.77.84 1.235 1.911 1.235 3.221 0 4.609-2.807 5.624-5.479 5.921.43.372.823 1.102.823 2.222v3.293c0 .319.192.694.801.576 4.765-1.589 8.199-6.086 8.199-11.386 0-6.627-5.373-12-12-12z"
                ></path>
              </svg>
              GitHub
            </a>
          </li>
          <li>
            <a
              href="https://github.com/piffio/rushomon/issues"
              target="_blank"
              rel="noopener noreferrer"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >Report Issues</a
            >
          </li>
          <li>
            <a
              href="https://github.com/piffio/rushomon/discussions"
              target="_blank"
              rel="noopener noreferrer"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >Discussions</a
            >
          </li>
        </ul>
      </div>

      <!-- Legal Links -->
      <div>
        <h3 class="font-semibold text-gray-900 mb-3">Legal</h3>
        <ul class="space-y-2 text-sm">
          <li>
            <a
              href="/terms"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >Terms of Service</a
            >
          </li>
          <li>
            <a
              href="/privacy"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >Privacy Policy</a
            >
          </li>
          <li>
            <a
              href="/terms#abuse-policy"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >Abuse Policy</a
            >
          </li>
          <li>
            <a
              href="/report"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >Report Abuse</a
            >
          </li>
          <li>
            <a
              href="https://github.com/piffio/rushomon/blob/main/LICENSE.md"
              target="_blank"
              rel="noopener noreferrer"
              class="text-gray-600 hover:text-orange-600 transition-colors"
              >License</a
            >
          </li>
        </ul>
      </div>
    </div>

    <!-- Copyright -->
    <div
      class="border-t border-gray-200 mt-8 pt-8 text-center text-sm text-gray-600"
    >
      <p>
        © {new Date().getFullYear()} Rushomon. Open source under
        <a
          href="https://github.com/piffio/rushomon/blob/main/LICENSE.md"
          target="_blank"
          rel="noopener noreferrer"
          class="text-gray-600 hover:text-orange-600 transition-colors"
          >Affero General Public License v3.0.</a
        >
      </p>
      <p class="mt-2">
        Built by
        <a
          href="https://sergiovisinoni.com"
          target="_blank"
          rel="noopener noreferrer"
          class="text-gray-600 hover:text-orange-600 transition-colors"
          >Sergio Visinoni</a
        >.
      </p>
    </div>
  </div>
</footer>
