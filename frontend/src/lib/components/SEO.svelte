<script lang="ts">
  import { PUBLIC_VITE_SITE_URL } from "$app/env/public";
  import { page } from "$app/state";

  interface Props {
    title: string;
    description?: string;
    canonical?: string;
    ogType?: string;
    noindex?: boolean;
  }

  const props: Props = $props();

  const siteUrl = PUBLIC_VITE_SITE_URL || "https://rushomon.cc";
  const canonical = $derived(
    props.canonical || `${siteUrl}${page.url.pathname}`
  );
</script>

<svelte:head>
  <title>{props.title} – Rushomon</title>
  {#if props.description}
    <meta name="description" content={props.description} />
  {/if}
  {#if props.noindex}
    <meta name="robots" content="noindex, follow" />
  {/if}

  <!-- Canonical URL -->
  <link rel="canonical" href={canonical} />

  <!-- Open Graph tags -->
  <meta property="og:type" content={props.ogType} />
  <meta property="og:site_name" content="Rushomon" />
  <meta property="og:title" content={`${props.title} – Rushomon`} />
  {#if props.description}
    <meta property="og:description" content={props.description} />
  {/if}
  <meta property="og:url" content={canonical} />
  <meta property="og:image" content={`${siteUrl}/favicon-192x192.png`} />
  <meta property="og:image:width" content="192" />
  <meta property="og:image:height" content="192" />

  <!-- Twitter/X Card tags -->
  <meta name="twitter:card" content="summary" />
  <meta name="twitter:title" content={`${props.title} – Rushomon`} />
  {#if props.description}
    <meta name="twitter:description" content={props.description} />
  {/if}
  <meta name="twitter:image" content={`${siteUrl}/favicon-192x192.png`} />
</svelte:head>
