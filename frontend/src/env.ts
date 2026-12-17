import { defineEnvVars } from "@sveltejs/kit/env";

export const variables = defineEnvVars({
  PUBLIC_VITE_API_BASE_URL: { public: true, static: true },
  PUBLIC_VITE_SHORT_LINK_BASE_URL: { public: true, static: true },
  PUBLIC_VITE_DOCS_URL: { public: true, static: true },
  // Optional: SEO.svelte falls back to https://rushomon.cc when it is unset or empty.
  PUBLIC_VITE_SITE_URL: {
    public: true,
    static: true,
    schema: (value) => value || undefined
  }
});
