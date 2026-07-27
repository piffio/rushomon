import adapterStatic from "@sveltejs/adapter-static";
import { sveltekit } from "@sveltejs/kit/vite";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [
    tailwindcss(),
    sveltekit({
      adapter: adapterStatic({
        pages: "build",
        assets: "build",
        fallback: "fallback.html", // Use different name to preserve index.html
        precompress: true,
        strict: false // Allow dynamic routes with fallback
      }),
      paths: {
        origin: process.env.PUBLIC_VITE_SITE_URL || "https://rushomon.cc"
      },
      prerender: {
        entries: [
          "/",
          "/pricing",
          "/terms",
          "/privacy",
          "/report",
          "/login",
          "/alternatives/bitly",
          "/alternatives/dub",
          "/alternatives/short-io",
          "/compare/rushomon-vs-bitly",
          "/compare/rushomon-vs-dub",
          "/compare/rushomon-vs-short-io",
          "/use-cases/self-hosted",
          "/use-cases/open-source",
          "/use-cases/teams"
        ], // Explicitly prerender key routes
        handleUnseenRoutes: "ignore" // Don't fail if routes are not found during crawling
      }
    })
  ]
});
