<script lang="ts">
  import { browser } from "$app/env";
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import {
    PUBLIC_VITE_API_BASE_URL,
    PUBLIC_VITE_SHORT_LINK_BASE_URL
  } from "$app/env/public";
  import type { UserAgentCount } from "#lib/types/api.ts";
  import { destinationLabel } from "#lib/utils/destination.ts";
  import {
    ArcElement,
    BarController,
    BarElement,
    CategoryScale,
    Chart,
    DoughnutController,
    Filler,
    Legend,
    LinearScale,
    LineController,
    LineElement,
    PointElement,
    Tooltip
  } from "chart.js";
  import countries from "i18n-iso-countries";
  import enLocale from "i18n-iso-countries/langs/en.json";
  import { onDestroy, onMount } from "svelte";
  import { SvelteMap, SvelteURLSearchParams } from "svelte/reactivity";
  import { UAParser } from "ua-parser-js";

  // Register the English locale for browser environment
  countries.registerLocale(enLocale);

  Chart.register(
    LineController,
    LineElement,
    PointElement,
    LinearScale,
    CategoryScale,
    Filler,
    Tooltip,
    Legend,
    DoughnutController,
    ArcElement,
    BarController,
    BarElement
  );

  const { data } = $props();

  // Get tier from page data
  const tier = $derived(data.tier || "free");

  // Helper to check if user has access to a tier level
  function hasTierAccess(requiredTier: string): boolean {
    const tierLevels: Record<string, number> = {
      free: 0,
      pro: 1,
      business: 2,
      unlimited: 3
    };
    return tierLevels[tier] >= tierLevels[requiredTier];
  }

  const SHORT_LINK_BASE =
    PUBLIC_VITE_SHORT_LINK_BASE_URL ||
    PUBLIC_VITE_API_BASE_URL ||
    "http://localhost:8787";

  const link = $derived(data.analytics?.link ?? data.link);
  const analytics = $derived(data.analytics);
  const days = $derived(data.days ?? 7);
  const shortUrl = $derived(
    link
      ? link.custom_domain
        ? `https://${link.custom_domain}/${link.short_code}`
        : `${SHORT_LINK_BASE}/${link.short_code}`
      : ""
  );

  // Reset loading state when data loads
  $effect(() => {
    if (data.analytics || data.link) {
      loadingRange = null;
    }
  });

  const timeRanges = [
    { label: "Last 7 days", value: 7, minTier: "free" },
    { label: "Last 30 days", value: 30, minTier: "pro" },
    { label: "Last 90 days", value: 90, minTier: "pro" },
    { label: "Last year", value: 365, minTier: "pro" },
    { label: "Last 3 years", value: 0, minTier: "business" }
  ];

  // Track which locked button was clicked for popover
  let lockedPopoverOpen = $state<string | null>(null);

  // Track which time range is currently loading
  let loadingRange = $state<number | null>(null);

  // Close popover when clicking outside
  function handleGlobalClick(event: MouseEvent) {
    const target = event.target as Element;
    if (!target.closest(".relative")) {
      lockedPopoverOpen = null;
    }
  }

  onMount(() => {
    document.addEventListener("click", handleGlobalClick);
  });

  onDestroy(() => {
    if (browser) {
      document.removeEventListener("click", handleGlobalClick);
    }
  });

  function selectTimeRange(range: (typeof timeRanges)[0]) {
    // If locked, show popover instead of navigating
    if (!hasTierAccess(range.minTier)) {
      lockedPopoverOpen = range.label;
      return;
    }

    // Set loading state for this specific range
    loadingRange = range.value;

    const params = new SvelteURLSearchParams(page.url.search);
    if (range.value === 7) {
      params.delete("days");
    } else {
      params.set("days", range.value.toString());
    }
    const query = params.toString();
    goto(`${page.url.pathname}${query ? `?${query}` : ""}`, {
      refreshAll: true
    });
  }

  function closePopover() {
    lockedPopoverOpen = null;
  }

  function getUpsellMessage(range: (typeof timeRanges)[0]): string {
    if (range.minTier === "business") {
      return "Upgrade to Business for unlimited analytics history";
    }
    return `Upgrade to ${range.minTier.charAt(0).toUpperCase() + range.minTier.slice(1)} to access ${range.label.toLowerCase()} analytics`;
  }

  // Country code to name mapping
  function countryCodeToName(code: string): string {
    if (!code || code === "Unknown") return code;

    const upperCode = code.toUpperCase();
    const name = countries.getName(upperCode, "en");

    return name || code;
  }

  // Country code to emoji flag
  function countryFlag(code: string): string {
    if (!code || code === "Unknown" || code.length !== 2) return "🌍";
    const codePoints = code
      .toUpperCase()
      .split("")
      .map((char) => 127397 + char.charCodeAt(0));
    return String.fromCodePoint(...codePoints);
  }

  // Parse user agents client-side
  interface ParsedUA {
    browser: string;
    os: string;
    count: number;
  }

  function parseUserAgents(agents: UserAgentCount[]): ParsedUA[] {
    return agents.map((a) => {
      const parser = new UAParser(a.user_agent);
      return {
        browser: parser.getBrowser().name || "Unknown",
        os: parser.getOS().name || "Unknown",
        count: a.count
      };
    });
  }

  // Aggregate parsed UAs by browser
  function aggregateByBrowser(
    parsed: ParsedUA[]
  ): { name: string; count: number }[] {
    const map = new SvelteMap<string, number>();
    for (const p of parsed) {
      map.set(p.browser, (map.get(p.browser) || 0) + p.count);
    }
    return Array.from(map.entries())
      .map(([name, count]) => ({ name, count }))
      .sort((a, b) => b.count - a.count);
  }

  // Aggregate parsed UAs by OS
  function aggregateByOS(
    parsed: ParsedUA[]
  ): { name: string; count: number }[] {
    const map = new SvelteMap<string, number>();
    for (const p of parsed) {
      map.set(p.os, (map.get(p.os) || 0) + p.count);
    }
    return Array.from(map.entries())
      .map(([name, count]) => ({ name, count }))
      .sort((a, b) => b.count - a.count);
  }

  const parsedUAs = $derived(
    analytics ? parseUserAgents(analytics.top_user_agents) : []
  );
  const browserData = $derived(aggregateByBrowser(parsedUAs));
  const osData = $derived(aggregateByOS(parsedUAs));

  // Chart instances
  let clicksChartCanvas: HTMLCanvasElement = $state(null!);
  let browserChartCanvas: HTMLCanvasElement = $state(null!);
  let osChartCanvas: HTMLCanvasElement = $state(null!);
  let clicksChart: Chart | null = null;
  let browserChart: Chart | null = null;
  let osChart: Chart | null = null;

  const chartColors = [
    "#f97316",
    "#3b82f6",
    "#10b981",
    "#8b5cf6",
    "#ef4444",
    "#f59e0b",
    "#06b6d4",
    "#ec4899",
    "#84cc16",
    "#6366f1"
  ];

  function createClicksChart() {
    if (!clicksChartCanvas || !analytics) return;
    if (clicksChart) clicksChart.destroy();

    const labels = analytics.clicks_over_time.map((d) => {
      const date = new Date(d.date + "T00:00:00");
      return date.toLocaleDateString("en-US", {
        month: "short",
        day: "numeric"
      });
    });
    const values = analytics.clicks_over_time.map((d) => d.count);

    clicksChart = new Chart(clicksChartCanvas, {
      type: "line",
      data: {
        labels,
        datasets: [
          {
            label: "Clicks",
            data: values,
            borderColor: "#f97316",
            backgroundColor: "rgba(249, 115, 22, 0.1)",
            fill: true,
            tension: 0.3,
            pointRadius: values.length > 60 ? 0 : 3,
            pointHoverRadius: 5,
            borderWidth: 2
          }
        ]
      },
      options: {
        responsive: true,
        maintainAspectRatio: false,
        plugins: {
          legend: { display: false },
          tooltip: {
            mode: "index",
            intersect: false
          }
        },
        scales: {
          x: {
            grid: { display: false },
            ticks: {
              maxTicksLimit: 10,
              font: { size: 11 }
            }
          },
          y: {
            beginAtZero: true,
            ticks: {
              precision: 0,
              font: { size: 11 }
            },
            grid: { color: "rgba(0,0,0,0.05)" }
          }
        },
        interaction: {
          mode: "nearest",
          axis: "x",
          intersect: false
        }
      }
    });
  }

  function createBrowserChart() {
    if (!browserChartCanvas || browserData.length === 0) return;
    if (browserChart) browserChart.destroy();

    const total = browserData.reduce((sum, b) => sum + b.count, 0);
    const percentages = browserData.map((b) =>
      ((b.count / total) * 100).toFixed(1)
    );

    browserChart = new Chart(browserChartCanvas, {
      type: "doughnut",
      data: {
        labels: browserData.map((b, i) => `${b.name} (${percentages[i]}%)`),
        datasets: [
          {
            data: browserData.map((b) => b.count),
            backgroundColor: chartColors.slice(0, browserData.length),
            borderWidth: 2,
            borderColor: "#fff"
          }
        ]
      },
      options: {
        responsive: true,
        maintainAspectRatio: false,
        plugins: {
          legend: {
            position: "bottom",
            labels: { padding: 12, font: { size: 11 } }
          },
          tooltip: {
            callbacks: {
              label: function (context) {
                const label = context.label || "";
                const value = context.parsed;
                const percentage = ((value / total) * 100).toFixed(1);
                return `${label}: ${value} (${percentage}%)`;
              }
            }
          }
        },
        cutout: "60%"
      }
    });
  }

  function createOSChart() {
    if (!osChartCanvas || osData.length === 0) return;
    if (osChart) osChart.destroy();

    const total = osData.reduce((sum, o) => sum + o.count, 0);
    const percentages = osData.map((o) => ((o.count / total) * 100).toFixed(1));

    osChart = new Chart(osChartCanvas, {
      type: "doughnut",
      data: {
        labels: osData.map((o, i) => `${o.name} (${percentages[i]}%)`),
        datasets: [
          {
            data: osData.map((o) => o.count),
            backgroundColor: chartColors.slice(0, osData.length),
            borderWidth: 2,
            borderColor: "#fff"
          }
        ]
      },
      options: {
        responsive: true,
        maintainAspectRatio: false,
        plugins: {
          legend: {
            position: "bottom",
            labels: { padding: 12, font: { size: 11 } }
          },
          tooltip: {
            callbacks: {
              label: function (context) {
                const label = context.label || "";
                const value = context.parsed;
                const percentage = ((value / total) * 100).toFixed(1);
                return `${label}: ${value} (${percentage}%)`;
              }
            }
          }
        },
        cutout: "60%"
      }
    });
  }

  onMount(() => {
    createClicksChart();
    createBrowserChart();
    createOSChart();
  });

  onDestroy(() => {
    clicksChart?.destroy();
    browserChart?.destroy();
    osChart?.destroy();
  });

  // Recreate charts when analytics data changes
  $effect(() => {
    if (analytics) {
      // Need to tick so canvas refs are ready
      setTimeout(() => {
        createClicksChart();
        createBrowserChart();
        createOSChart();
      }, 0);
    }
  });

  function formatDate(timestamp: number): string {
    return new Date(timestamp * 1000).toLocaleDateString();
  }

  let copySuccess = $state(false);
  async function copyToClipboard() {
    try {
      await navigator.clipboard.writeText(shortUrl);
      copySuccess = true;
      setTimeout(() => (copySuccess = false), 2000);
    } catch (err) {
      console.error("Failed to copy:", err);
    }
  }
</script>

<svelte:head>
  <title>{link?.title || link?.short_code || "Link"} - Analytics</title>
</svelte:head>

<div class="min-h-screen bg-gray-50">
  <div class="max-w-6xl mx-auto px-4 py-8">
    {#if data.error}
      <div class="bg-red-50 border border-red-200 rounded-xl p-6 text-center">
        <p class="text-red-600 font-medium">{data.error}</p>
        <a
          href="/dashboard"
          class="text-orange-600 hover:underline mt-2 inline-block"
        >
          Return to Dashboard
        </a>
      </div>
    {:else if link && analytics}
      <!-- Link Summary Header -->
      <div class="bg-white border-2 border-gray-200 rounded-xl p-6 mb-6">
        <div
          class="flex flex-col gap-4 sm:flex-row sm:items-start sm:justify-between"
        >
          <div class="flex-1 min-w-0">
            <h1 class="text-2xl font-bold text-gray-900 truncate mb-2">
              {link.title || link.short_code}
            </h1>
            <div class="flex items-center gap-3 text-sm flex-wrap">
              <a
                href={shortUrl}
                target="_blank"
                rel="noopener noreferrer"
                class="font-medium text-orange-600 hover:text-orange-700 hover:underline"
              >
                {shortUrl}
              </a>
              <span class="text-gray-400">→</span>
              {#if link.is_template}
                <span
                  class="inline-flex min-w-0 items-center gap-2 text-gray-600"
                  title={link.destination_url}
                >
                  <span
                    class="rounded bg-indigo-100 px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-indigo-700"
                    >Template</span
                  >
                  <span class="truncate font-mono text-xs"
                    >{link.destination_url}</span
                  >
                </span>
              {:else}
                <a
                  href={link.destination_url}
                  target="_blank"
                  rel="noopener noreferrer"
                  class="text-gray-600 hover:text-gray-900 hover:underline truncate"
                  title={link.destination_url}
                >
                  {destinationLabel(link.destination_url)}
                </a>
              {/if}
              <button
                onclick={copyToClipboard}
                class="ml-1 p-1.5 rounded-md transition-colors {copySuccess
                  ? 'bg-green-100 text-green-700'
                  : 'bg-gray-100 hover:bg-gray-200 text-gray-600'}"
                title="Copy short link"
              >
                {#if copySuccess}
                  <svg
                    class="w-4 h-4"
                    fill="none"
                    stroke="currentColor"
                    viewBox="0 0 24 24"
                  >
                    <path
                      stroke-linecap="round"
                      stroke-linejoin="round"
                      stroke-width="2"
                      d="M5 13l4 4L19 7"
                    ></path>
                  </svg>
                {:else}
                  <svg
                    class="w-4 h-4"
                    fill="none"
                    stroke="currentColor"
                    viewBox="0 0 24 24"
                  >
                    <path
                      stroke-linecap="round"
                      stroke-linejoin="round"
                      stroke-width="2"
                      d="M8 16H6a2 2 0 01-2-2V6a2 2 0 012-2h8a2 2 0 012 2v2m-6 12h8a2 2 0 002-2v-8a2 2 0 00-2-2h-8a2 2 0 00-2 2v8a2 2 0 002 2z"
                    ></path>
                  </svg>
                {/if}
              </button>
            </div>
          </div>

          <!-- Summary Stats -->
          <div class="flex items-center gap-6 text-center sm:flex-shrink-0">
            <div>
              <p class="text-3xl font-bold text-gray-900">
                {link.click_count}
              </p>
              <p class="text-xs text-gray-500 uppercase tracking-wide">
                Total Clicks
              </p>
            </div>
            <div class="w-px h-10 bg-gray-200"></div>
            <div>
              <p class="text-3xl font-bold text-orange-600">
                {analytics.total_clicks_in_range}
              </p>

              <p class="text-xs text-gray-500 uppercase tracking-wide">
                {#if days === 0}
                  All Time
                {:else}
                  Last {days}d
                {/if}
              </p>
            </div>
            <div class="w-px h-10 bg-gray-200"></div>
            <div>
              <p class="text-sm text-gray-500">Created</p>
              <p class="text-sm font-medium text-gray-900">
                {formatDate(link.created_at)}
              </p>
            </div>
          </div>
        </div>
      </div>

      <!-- Time Range Selector -->
      <div
        class="time-range-grid flex items-center gap-2 mb-6 flex-wrap relative md:flex-row"
      >
        {#each timeRanges as range (range.value)}
          {@const isLocked = !hasTierAccess(range.minTier)}
          {@const isSelected = days === range.value}
          <div class="relative">
            <button
              onclick={() => selectTimeRange(range)}
              disabled={loadingRange !== null}
              class="time-range-button px-4 py-2 text-sm font-medium rounded-lg transition-colors flex items-center gap-1.5 justify-center min-h-[44px] w-full {isSelected
                ? 'bg-orange-600 text-white'
                : isLocked
                  ? 'bg-gray-100 border border-gray-200 text-gray-400 cursor-pointer hover:bg-gray-200'
                  : 'bg-white border border-gray-200 text-gray-700 hover:bg-gray-50'} {loadingRange !==
              null
                ? 'opacity-60 cursor-not-allowed'
                : ''}"
            >
              {#if loadingRange === range.value}
                <svg
                  class="animate-spin h-4 w-4"
                  fill="none"
                  viewBox="0 0 24 24"
                >
                  <circle
                    class="opacity-25"
                    cx="12"
                    cy="12"
                    r="10"
                    stroke="currentColor"
                    stroke-width="4"
                  ></circle>
                  <path
                    class="opacity-75"
                    fill="currentColor"
                    d="m4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4zm2 5.291A7.962 7.962 0 014 12H0c0 3.042 1.135 5.824 3 7.938l3-2.647z"
                  ></path>
                </svg>
              {/if}
              {range.label}
              {#if isLocked}
                <svg
                  class="w-3.5 h-3.5 flex-shrink-0"
                  fill="none"
                  stroke="currentColor"
                  viewBox="0 0 24 24"
                >
                  <path
                    stroke-linecap="round"
                    stroke-linejoin="round"
                    stroke-width="2"
                    d="M12 15v2m-6 4h12a2 2 0 002-2v-6a2 2 0 00-2-2H6a2 2 0 00-2 2v6a2 2 0 002 2zm10-10V7a4 4 0 00-8 0v4h8z"
                  ></path>
                </svg>
              {/if}
            </button>

            <!-- Upsell Popover -->
            {#if lockedPopoverOpen === range.label}
              <div
                class="absolute top-full left-0 mt-2 w-56 bg-white border border-gray-200 rounded-xl shadow-lg p-3 z-20 text-sm"
              >
                <p class="text-gray-700 mb-2">
                  {getUpsellMessage(range)}
                </p>
                <a
                  href="/pricing"
                  class="block w-full text-center px-3 py-1.5 bg-orange-500 text-white rounded-lg font-medium hover:bg-orange-600 transition-colors"
                >
                  Upgrade to {range.minTier === "business" ? "Business" : "Pro"} →
                </a>
                <button
                  onclick={closePopover}
                  class="mt-1 w-full text-center text-xs text-gray-400 hover:text-gray-600"
                  >Dismiss</button
                >
              </div>
            {/if}
          </div>
        {/each}
      </div>

      <style>
        /* Mobile: 2x3 grid layout */
        .time-range-grid {
          display: grid;
          grid-template-columns: repeat(3, 1fr);
          gap: 0.5rem;
        }

        /* Desktop: flex row */
        @media (min-width: 768px) {
          .time-range-grid {
            display: flex;
            flex-direction: row;
            flex-wrap: wrap;
            gap: 0.5rem;
          }

          .time-range-button {
            width: auto;
            min-width: fit-content;
          }
        }

        /* Small mobile: adjust grid for better spacing */
        @media (max-width: 380px) {
          .time-range-grid {
            grid-template-columns: repeat(2, 1fr);
          }
        }
      </style>

      <!-- Clicks Over Time Chart -->
      <div class="bg-white border-2 border-gray-200 rounded-xl p-6 mb-6">
        <h2 class="text-lg font-semibold text-gray-900 mb-4">
          Clicks Over Time
        </h2>
        {#if analytics.clicks_over_time.length === 0}
          <div
            class="h-64 flex flex-col items-center justify-center text-gray-400 px-4"
          >
            {#if analytics.analytics_gated && analytics.gated_reason === "retention_limited"}
              <svg
                class="w-12 h-12 text-orange-500 mb-3"
                fill="none"
                stroke="currentColor"
                viewBox="0 0 24 24"
              >
                <path
                  stroke-linecap="round"
                  stroke-linejoin="round"
                  stroke-width="2"
                  d="M12 15v2m-6 4h12a2 2 0 002-2v-6a2 2 0 00-2-2H6a2 2 0 00-2 2v6a2 2 0 002 2zm10-10V7a4 4 0 00-8 0v4h8z"
                ></path>
              </svg>
              <p class="text-center mb-3">
                This time range exceeds your free tier analytics retention.
              </p>
              <a
                href="/pricing"
                class="inline-flex items-center gap-2 px-4 py-2 bg-orange-600 text-white rounded-lg hover:bg-orange-700 transition-colors"
              >
                <svg
                  class="w-4 h-4"
                  fill="none"
                  stroke="currentColor"
                  viewBox="0 0 24 24"
                >
                  <path
                    stroke-linecap="round"
                    stroke-linejoin="round"
                    stroke-width="2"
                    d="M13 7l5 5m0 0l-5 5m5-5H6"
                  ></path>
                </svg>
                Upgrade to view full analytics
              </a>
            {:else}
              <p>No click data for this period</p>
            {/if}
          </div>
        {:else}
          <div class="h-64">
            <canvas bind:this={clicksChartCanvas}></canvas>
          </div>
        {/if}
      </div>

      <!-- Stats Grid: 2x2 -->
      <div class="grid grid-cols-1 md:grid-cols-2 gap-6">
        <!-- Top Referrers -->
        <div class="bg-white border-2 border-gray-200 rounded-xl p-6">
          <h2 class="text-lg font-semibold text-gray-900 mb-4">
            Top Referrers
          </h2>
          {#if analytics.top_referrers.length === 0}
            {#if analytics.analytics_gated && analytics.gated_reason === "retention_limited"}
              <div class="text-center py-4">
                <p class="text-gray-400 text-sm mb-2">
                  Upgrade to view referrer data
                </p>
                <a
                  href="/pricing"
                  class="text-orange-600 hover:text-orange-700 text-sm font-medium"
                  >View pricing plans →</a
                >
              </div>
            {:else}
              <p class="text-gray-400 text-sm">No referrer data</p>
            {/if}
          {:else}
            <div class="space-y-3">
              {#each analytics.top_referrers as ref, refIdx (ref.referrer)}
                {@const maxCount = analytics.top_referrers[0].count}
                <div class="flex items-center gap-3">
                  <span class="text-xs text-gray-400 w-5 text-right"
                    >{refIdx + 1}</span
                  >
                  <div class="flex-1 min-w-0">
                    <div class="flex items-center justify-between mb-1">
                      <span class="text-sm text-gray-900 truncate"
                        >{ref.referrer}</span
                      >
                      <span class="text-sm font-medium text-gray-600 ml-2"
                        >{ref.count}</span
                      >
                    </div>
                    <div class="w-full bg-gray-100 rounded-full h-1.5">
                      <div
                        class="bg-blue-500 h-1.5 rounded-full"
                        style="width: {(ref.count / maxCount) * 100}%"
                      ></div>
                    </div>
                  </div>
                </div>
              {/each}
            </div>
          {/if}
        </div>

        <!-- Top Countries -->
        <div class="bg-white border-2 border-gray-200 rounded-xl p-6">
          <h2 class="text-lg font-semibold text-gray-900 mb-4">
            Top Countries
          </h2>
          {#if analytics.top_countries.length === 0}
            {#if analytics.analytics_gated && analytics.gated_reason === "retention_limited"}
              <div class="text-center py-4">
                <p class="text-gray-400 text-sm mb-2">
                  Upgrade to view country data
                </p>
                <a
                  href="/pricing"
                  class="text-orange-600 hover:text-orange-700 text-sm font-medium"
                  >View pricing plans →</a
                >
              </div>
            {:else}
              <p class="text-gray-400 text-sm">No country data</p>
            {/if}
          {:else}
            <div class="space-y-3">
              {#each analytics.top_countries as country (country.country)}
                {@const maxCount = analytics.top_countries[0].count}
                <div class="flex items-center gap-3">
                  <span class="text-lg">{countryFlag(country.country)}</span>
                  <div class="flex-1 min-w-0">
                    <div class="flex items-center justify-between mb-1">
                      <span class="text-sm text-gray-900"
                        >{countryCodeToName(country.country)}</span
                      >
                      <span class="text-sm font-medium text-gray-600 ml-2"
                        >{country.count}</span
                      >
                    </div>
                    <div class="w-full bg-gray-100 rounded-full h-1.5">
                      <div
                        class="bg-green-500 h-1.5 rounded-full"
                        style="width: {(country.count / maxCount) * 100}%"
                      ></div>
                    </div>
                  </div>
                </div>
              {/each}
            </div>
          {/if}
        </div>

        <!-- Browser Breakdown -->
        <div class="bg-white border-2 border-gray-200 rounded-xl p-6">
          <h2 class="text-lg font-semibold text-gray-900 mb-4">Browsers</h2>
          {#if browserData.length === 0}
            {#if analytics.analytics_gated && analytics.gated_reason === "retention_limited"}
              <div class="text-center py-4">
                <p class="text-gray-400 text-sm mb-2">
                  Upgrade to view browser data
                </p>
                <a
                  href="/pricing"
                  class="text-orange-600 hover:text-orange-700 text-sm font-medium"
                  >View pricing plans →</a
                >
              </div>
            {:else}
              <p class="text-gray-400 text-sm">No browser data</p>
            {/if}
          {:else}
            <div class="h-56">
              <canvas bind:this={browserChartCanvas}></canvas>
            </div>
          {/if}
        </div>

        <!-- OS Breakdown -->
        <div class="bg-white border-2 border-gray-200 rounded-xl p-6">
          <h2 class="text-lg font-semibold text-gray-900 mb-4">
            Operating Systems
          </h2>
          {#if osData.length === 0}
            {#if analytics.analytics_gated && analytics.gated_reason === "retention_limited"}
              <div class="text-center py-4">
                <p class="text-gray-400 text-sm mb-2">
                  Upgrade to view OS data
                </p>
                <a
                  href="/pricing"
                  class="text-orange-600 hover:text-orange-700 text-sm font-medium"
                  >View pricing plans →</a
                >
              </div>
            {:else}
              <p class="text-gray-400 text-sm">No OS data</p>
            {/if}
          {:else}
            <div class="h-56">
              <canvas bind:this={osChartCanvas}></canvas>
            </div>
          {/if}
        </div>
      </div>
    {:else}
      <!-- Loading state -->
      <div class="flex items-center justify-center py-20">
        <div
          class="animate-spin rounded-full h-8 w-8 border-b-2 border-orange-600"
        ></div>
      </div>
    {/if}
  </div>
</div>
