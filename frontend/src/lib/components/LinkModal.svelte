<script lang="ts">
  import type { CustomDomain } from "#lib/api/domains.ts";
  import { PUBLIC_VITE_DOCS_URL } from "$app/env/public";
  import { linksApi, tagsApi } from "#lib/api/links.ts";
  import TagInput from "#lib/components/TagInput.svelte";
  import TemplateDestinationInput from "#lib/components/TemplateDestinationInput.svelte";
  import type {
    CreateLinkRequest,
    Link,
    LinkStatus,
    TagWithCount,
    UpdateLinkRequest,
    UsageResponse,
    UtmParams
  } from "#lib/types/api.ts";
  import { debounce, fetchUrlTitle } from "#lib/utils/url-title.ts";
  import { backdropClose } from "#lib/actions/backdropClose.ts";
  import { buildMailto, isMailto, parseMailto } from "#lib/utils/mailto.ts";
  import {
    DEFAULT_MIN_CUSTOM_CODE_LENGTH,
    MAX_SHORT_CODE_LENGTH
  } from "#lib/constants.ts";
  import { createEventDispatcher, onMount } from "svelte";

  const DOCS_URL = PUBLIC_VITE_DOCS_URL || "https://doc.rushomon.cc";

  const TEMPLATE_SOURCE_MAX_BYTES = 4096;
  const TEMPLATE_DOCS_URL = `${DOCS_URL}/docs/template-redirects#supported-subset`;
  const TEMPLATE_VARIABLES = [
    { name: "request.url", example: "https://sho.rt/sale?ref=email" },
    { name: "request.method", example: "GET" },
    { name: "request.scheme", example: "https" },
    { name: "request.host", example: "sho.rt" },
    { name: "request.path", example: "/sale" },
    { name: "request.query_string", example: "ref=email&tag=new" },
    { name: "request.query", example: '{"ref":"email","tag":"new"}' },
    {
      name: "request.query_all",
      example: '{"tag":["sale","new"]}'
    },
    {
      name: "request.headers",
      example: '{"accept-language":"en-CA,en;q=0.9"}'
    },
    { name: "request.user_agent", example: "Mozilla/5.0 ..." },
    { name: "request.referrer", example: "https://newsletter.example" },
    {
      name: "request.accept_language",
      example: "en-CA,en;q=0.9,fr;q=0.8"
    },
    { name: "request.country", example: "CA" },
    { name: "request.city", example: "Montreal" },
    { name: "request.device", example: "ios" },
    { name: "link.short_code", example: "summer-sale" },
    { name: "link.hostname", example: "sho.rt" },
    { name: "link.is_custom_domain", example: "true" }
  ];

  const TEMPLATE_FUNCTIONS = [{ name: "now()" }, { name: "randrange()" }];
  const TEMPLATE_TESTS = [
    { name: "defined" },
    { name: "undefined" },
    { name: "none" }
  ];
  const TEMPLATE_FILTERS = [
    { name: "default" },
    { name: "urlencode" },
    { name: "lower" },
    { name: "upper" },
    { name: "trim" },
    { name: "int" },
    { name: "float" },
    { name: "string" },
    { name: "bool" },
    { name: "round" },
    { name: "length" },
    { name: "join" },
    { name: "first" },
    { name: "random" },
    { name: "dateformat" },
    { name: "timeformat" },
    { name: "datetimeformat" }
  ];

  type LinkType = "web" | "email";

  interface Props {
    link?: Link | null;
    isOpen?: boolean;
    usage?: UsageResponse | null;
    activeDomains?: CustomDomain[];
    templateDynamicHostsEnabled?: boolean;
    minShortCodeLength?: number;
    maxShortCodeLength?: number;
  }

  let {
    link = null,
    isOpen = $bindable(false),
    usage = null,
    activeDomains = [],
    templateDynamicHostsEnabled = false,
    // Provide default values if not passed down
    minShortCodeLength = DEFAULT_MIN_CUSTOM_CODE_LENGTH,
    maxShortCodeLength = MAX_SHORT_CODE_LENGTH
  }: Props = $props();

  const dispatch = createEventDispatcher<{ saved: Link }>();

  // Determine mode and tier-based feature availability
  const isEditMode = $derived(!!link);
  const allowCustomShortCode = $derived(
    usage?.limits?.allow_custom_short_code ?? false
  );
  const allowUtmParameters = $derived(
    usage?.limits?.allow_utm_parameters ?? false
  );
  const allowQueryForwarding = $derived(
    usage?.limits?.allow_query_forwarding ?? false
  );
  const allowDeviceRouting = $derived(
    usage?.limits?.allow_device_routing ?? false
  );
  const isProOrAbove = $derived(allowUtmParameters || allowQueryForwarding);
  const modalTitle = $derived(
    isEditMode ? "Edit Link" : "Create New Short Link"
  );

  // Form state
  let linkType = $state<LinkType>("web");
  let destinationUrl = $state("");
  let isTemplate = $state(false);
  let shortCode = $state("");

  // Email (mailto) composer state
  let emailTo = $state("");
  let emailSubject = $state("");
  let emailBody = $state("");
  let emailCc = $state("");
  let emailBcc = $state("");
  let showEmailCcBcc = $state(false);
  let title = $state("");
  let expiresAt = $state("");
  let status = $state<LinkStatus>("active");
  let tags = $state<string[]>([]);

  // Pro feature state
  let showUtmBuilder = $state(false);
  let utmSource = $state("");
  let utmMedium = $state("");
  let utmCampaign = $state("");
  let utmTerm = $state("");
  let utmContent = $state("");
  let utmRef = $state("");
  let forwardQueryParams = $state(false);
  let redirectType = $state("301"); // Default to 301 for SEO
  let redirectTypeBeforeTemplate = $state("301");

  // Device routing state
  let showDeviceRouting = $state(false);
  let iosUrl = $state("");
  let androidUrl = $state("");
  let desktopUrl = $state("");

  // Domain selection: default is the first active custom domain (if any), else "" (default domain)
  let selectedDomain = $state("");

  const hasUtmParams = $derived(
    !!(
      utmSource.trim() ||
      utmMedium.trim() ||
      utmCampaign.trim() ||
      utmTerm.trim() ||
      utmContent.trim() ||
      utmRef.trim()
    )
  );

  const hasDeviceUrls = $derived(
    !!(iosUrl.trim() || androidUrl.trim() || desktopUrl.trim())
  );

  const utf8Encoder = new TextEncoder();
  const templateSourceByteCount = $derived(
    utf8Encoder.encode(destinationUrl.trim()).length
  );

  function utf8ByteLength(value: string): number {
    return utf8Encoder.encode(value).length;
  }

  function buildPreviewUrl(): string {
    if (!destinationUrl) return "";

    const params = [];
    if (utmSource.trim())
      params.push(`utm_source=${encodeURIComponent(utmSource.trim())}`);
    if (utmMedium.trim())
      params.push(`utm_medium=${encodeURIComponent(utmMedium.trim())}`);
    if (utmCampaign.trim())
      params.push(`utm_campaign=${encodeURIComponent(utmCampaign.trim())}`);
    if (utmTerm.trim())
      params.push(`utm_term=${encodeURIComponent(utmTerm.trim())}`);
    if (utmContent.trim())
      params.push(`utm_content=${encodeURIComponent(utmContent.trim())}`);
    if (utmRef.trim())
      params.push(`utm_ref=${encodeURIComponent(utmRef.trim())}`);

    if (params.length === 0) return destinationUrl;

    const separator = destinationUrl.includes("?") ? "&" : "?";
    return destinationUrl + separator + params.join("&");
  }

  let loading = $state(false);
  let error = $state("");
  let isFetchingTitle = $state(false);
  let hasUserEnteredTitle = $state(false);
  // The last title we set programmatically (fetch or email suggestion). Used to
  // tell a genuine user edit apart from our own assignment: binding a
  // programmatic `title` change can still fire the input's oninput, so we only
  // treat it as user input when the field value diverges from this.
  let autoTitle = $state("");
  let availableTags = $state<TagWithCount[]>([]);

  onMount(async () => {
    try {
      availableTags = await tagsApi.list();
    } catch {
      // Non-critical: autocomplete just won't show suggestions
    }
  });

  // Refresh available tags when modal opens
  $effect(() => {
    if (isOpen) {
      refreshAvailableTags();
    }
  });

  async function refreshAvailableTags() {
    try {
      availableTags = await tagsApi.list();
    } catch {
      // Non-critical: autocomplete just won't show suggestions
    }
  }

  // Reset form fields
  function resetForm() {
    linkType = "web";
    destinationUrl = "";
    isTemplate = false;
    emailTo = "";
    emailSubject = "";
    emailBody = "";
    emailCc = "";
    emailBcc = "";
    showEmailCcBcc = false;
    shortCode = "";
    title = "";
    expiresAt = "";
    status = "active";
    tags = [];
    error = "";
    isFetchingTitle = false;
    hasUserEnteredTitle = false;
    autoTitle = "";
    utmSource = "";
    utmMedium = "";
    utmCampaign = "";
    utmTerm = "";
    utmContent = "";
    utmRef = "";
    forwardQueryParams = false;
    redirectType = "301"; // Reset to default
    redirectTypeBeforeTemplate = "301";
    showUtmBuilder = false;
    iosUrl = "";
    androidUrl = "";
    desktopUrl = "";
    showDeviceRouting = false;
    selectedDomain =
      activeDomains.length === 1 ? activeDomains[0].hostname : "";
    populatedLinkId = null;
  }

  // Track when we've populated the form to prevent re-population when user types
  let populatedLinkId = $state<string | null>(null);

  // Update form when link prop changes (for edit mode) OR when modal opens
  $effect(() => {
    if (isOpen) {
      if (link && link.id !== populatedLinkId) {
        // Edit mode: populate with link data (only if not already populated)
        destinationUrl = link.destination_url;
        isTemplate = link.is_template;
        // Email links open in Email mode with the composer fields populated.
        if (isMailto(link.destination_url)) {
          linkType = "email";
          const parts = parseMailto(link.destination_url);
          emailTo = parts.to;
          emailSubject = parts.subject;
          emailBody = parts.body;
          emailCc = parts.cc;
          emailBcc = parts.bcc;
          showEmailCcBcc = !!(parts.cc || parts.bcc);
        } else {
          linkType = "web";
        }
        shortCode = link.short_code;
        title = link.title || "";
        autoTitle = title;
        expiresAt = link.expires_at
          ? (() => {
              const date = new Date(link.expires_at * 1000);
              const year = date.getFullYear();
              const month = String(date.getMonth() + 1).padStart(2, "0");
              const day = String(date.getDate()).padStart(2, "0");
              const hours = String(date.getHours()).padStart(2, "0");
              const minutes = String(date.getMinutes()).padStart(2, "0");
              return `${year}-${month}-${day}T${hours}:${minutes}`;
            })()
          : "";
        status = link.status;
        tags = [...(link.tags ?? [])];
        // UTM + forwarding
        utmSource = link.utm_params?.utm_source || "";
        utmMedium = link.utm_params?.utm_medium || "";
        utmCampaign = link.utm_params?.utm_campaign || "";
        utmTerm = link.utm_params?.utm_term || "";
        utmContent = link.utm_params?.utm_content || "";
        utmRef = link.utm_params?.utm_ref || "";
        showUtmBuilder = false; // Always start collapsed
        forwardQueryParams = link.forward_query_params ?? false;
        redirectType = link.redirect_type || "301"; // Load existing redirect type
        redirectTypeBeforeTemplate = "301";
        // Device URLs
        iosUrl = link.ios_url || "";
        androidUrl = link.android_url || "";
        desktopUrl = link.desktop_url || "";
        showDeviceRouting = false; // Start collapsed
        error = "";
        populatedLinkId = link.id;
      } else if (!link) {
        // Create mode: reset form
        resetForm();
        populatedLinkId = null;
      }
    }
  });

  // When activeDomains loads (or changes), set the default selected domain for create mode
  $effect(() => {
    if (!isEditMode && activeDomains) {
      selectedDomain =
        activeDomains.length === 1 ? activeDomains[0].hostname : "";
    }
  });

  function handleClose() {
    if (!loading) {
      isOpen = false;
      resetForm();
    }
  }

  function hasFixedTemplateOrigin(value: string): boolean {
    const source = value.trim();
    const lowerSource = source.toLowerCase();
    const schemeLength = lowerSource.startsWith("https://")
      ? 8
      : lowerSource.startsWith("http://")
        ? 7
        : 0;
    if (schemeLength === 0) return false;

    const delimiterIndexes = ["{{", "{%", "{#"]
      .map((delimiter) => source.indexOf(delimiter))
      .filter((index) => index >= 0);
    const firstDelimiter =
      delimiterIndexes.length > 0
        ? Math.min(...delimiterIndexes)
        : source.length;

    const authoritySearch = source.slice(schemeLength);
    let authorityLength = authoritySearch.length;
    for (let index = 0; index < authoritySearch.length; index += 1) {
      if (["/", "?", "#"].includes(authoritySearch[index])) {
        authorityLength = index;
        break;
      }
    }
    const authorityEnd = schemeLength + authorityLength;
    if (authorityLength === 0 || firstDelimiter < authorityEnd) return false;

    try {
      const originUrl = new URL(source.slice(0, authorityEnd));
      return (
        ["http:", "https:"].includes(originUrl.protocol) && !!originUrl.host
      );
    } catch {
      return false;
    }
  }

  function validateTemplateSourceSizes(): boolean {
    if (!isTemplate) return true;

    const templateDestinations: Array<[string, string]> = [
      ["Destination template", destinationUrl],
      ["iOS template", iosUrl],
      ["Android template", androidUrl],
      ["Desktop template", desktopUrl]
    ];
    for (const [label, template] of templateDestinations) {
      if (utf8ByteLength(template.trim()) > TEMPLATE_SOURCE_MAX_BYTES) {
        error = `${label} exceeds the ${TEMPLATE_SOURCE_MAX_BYTES}-byte template source limit.`;
        return false;
      }
    }
    return true;
  }

  function validateFixedTemplateOrigins(): boolean {
    if (!isTemplate || templateDynamicHostsEnabled) return true;

    const templateDestinations: Array<[string, string]> = [
      ["Destination template", destinationUrl],
      ["iOS template", iosUrl],
      ["Android template", androidUrl],
      ["Desktop template", desktopUrl]
    ];
    for (const [label, template] of templateDestinations) {
      if (template.trim() && !hasFixedTemplateOrigin(template)) {
        error = `${label} must start with a fixed absolute HTTP/HTTPS origin because dynamic template hosts are disabled on this instance. Expressions may begin after the first '/', '?', or '#'.`;
        return false;
      }
    }
    return true;
  }

  async function handleSubmit(e: Event) {
    e.preventDefault();
    loading = true;
    error = "";

    try {
      const isEmail = linkType === "email";

      // In Email mode, serialise the composer fields into a mailto: URL.
      // UTM tagging, query forwarding, redirect type, and device routing don't
      // apply to mailto destinations, so they are omitted.
      let destination: string;
      if (isEmail) {
        // The recipient is optional, but the email must contain something.
        const hasContent =
          emailTo.trim() ||
          emailSubject.trim() ||
          emailBody.trim() ||
          emailCc.trim() ||
          emailBcc.trim();
        if (!hasContent) {
          error = "Enter a recipient, subject, or message for the email.";
          return;
        }
        destination = buildMailto({
          to: emailTo,
          subject: emailSubject,
          body: emailBody,
          cc: emailCc,
          bcc: emailBcc
        });
      } else {
        destination = destinationUrl.trim();
      }

      if (
        !isEmail &&
        (!validateTemplateSourceSizes() || !validateFixedTemplateOrigins())
      ) {
        return;
      }

      const utmParams: UtmParams | undefined =
        !isEmail && allowUtmParameters
          ? {
              utm_source: utmSource.trim() || undefined,
              utm_medium: utmMedium.trim() || undefined,
              utm_campaign: utmCampaign.trim() || undefined,
              utm_term: utmTerm.trim() || undefined,
              utm_content: utmContent.trim() || undefined,
              utm_ref: utmRef.trim() || undefined
            }
          : undefined;

      // TODO: Review in the future if we can avoid this

      let linkData: CreateLinkRequest & Partial<UpdateLinkRequest> = {
        destination_url: destination,
        is_template: !isEmail && isTemplate,
        title: title.trim() || undefined,
        tags: tags.length > 0 ? tags : undefined,
        utm_params: utmParams,
        forward_query_params:
          !isEmail && allowQueryForwarding ? forwardQueryParams : undefined,
        redirect_type: redirectType
      };

      // Handle device URLs: set, clear, or don't update (web links only).
      if (!isEmail && iosUrl.trim()) {
        linkData.ios_url = iosUrl.trim();
      } else if (link?.ios_url) {
        // Send clear_ios_url flag to explicitly clear iOS URL
        linkData.clear_ios_url = true;
      }

      if (!isEmail && androidUrl.trim()) {
        linkData.android_url = androidUrl.trim();
      } else if (link?.android_url) {
        // Send clear_android_url flag to explicitly clear Android URL
        linkData.clear_android_url = true;
      }

      if (!isEmail && desktopUrl.trim()) {
        linkData.desktop_url = desktopUrl.trim();
      } else if (link?.desktop_url) {
        // Send clear_desktop_url flag to explicitly clear Desktop URL
        linkData.clear_desktop_url = true;
      }

      // Handle expiration: set, clear, or don't update
      if (expiresAt) {
        const expiresAtTimestamp = Math.floor(
          new Date(expiresAt).getTime() / 1000
        );
        const nowTimestamp = Math.floor(Date.now() / 1000);
        const ttl = expiresAtTimestamp - nowTimestamp;

        // Cloudflare KV requires minimum 60 second TTL
        if (ttl < 60) {
          error = "Expiration must be at least 60 seconds in the future";
          return;
        }

        linkData.expires_at = expiresAtTimestamp;
      } else if (link?.expires_at) {
        // Send clear_expiration flag to explicitly clear expiration
        linkData.clear_expiration = true;
      }

      let savedLink: Link;

      if (isEditMode && link) {
        // Update existing link
        linkData.status = status;
        savedLink = await linksApi.update(link.id, linkData);
      } else {
        // Create new link
        if (shortCode) {
          linkData.short_code = shortCode;
        }
        if (selectedDomain) {
          linkData.custom_domain = selectedDomain;
        }
        savedLink = await linksApi.create(linkData);
      }

      // Dispatch event with saved link
      dispatch("saved", savedLink);

      // Reset form and close modal
      resetForm();
      isOpen = false;
    } catch (err: unknown) {
      error = err instanceof Error ? err.message : "An error occurred";
    } finally {
      loading = false;
    }
  }

  // Debounced function to fetch title when URL changes (only in create mode)
  const fetchTitleForUrl = debounce(async (url: string) => {
    // Don't fetch if in edit mode, user has already entered a title, or if URL is invalid
    if (
      isEditMode ||
      isTemplate ||
      hasUserEnteredTitle ||
      !url.trim() ||
      (!url.startsWith("http://") && !url.startsWith("https://"))
    ) {
      return;
    }

    isFetchingTitle = true;

    try {
      const fetchedTitle = await fetchUrlTitle(url.trim());
      // Only set the title if user hasn't entered one and we got a valid title
      if (!isTemplate && !hasUserEnteredTitle && fetchedTitle) {
        title = fetchedTitle;
        autoTitle = fetchedTitle;
      }
    } catch (err) {
      // Silently handle errors - title fetching is optional
      console.debug("Failed to fetch URL title:", err);
    } finally {
      isFetchingTitle = false;
    }
  }, 500); // 500ms debounce delay

  // Handle URL changes (only in create mode)
  $effect(() => {
    if (destinationUrl && !isEditMode && !isTemplate) {
      fetchTitleForUrl(destinationUrl);
    }
  });

  function setTemplateMode(value: boolean) {
    if (value === isTemplate) return;
    if (value) {
      redirectTypeBeforeTemplate = redirectType;
    }
    isTemplate = value;
    if (value) {
      redirectType = "307";
      isFetchingTitle = false;
    } else {
      redirectType = isProOrAbove ? redirectTypeBeforeTemplate : "301";
    }
  }

  function setLinkType(value: LinkType) {
    if (value === linkType) return;
    if (value === "email") {
      setTemplateMode(false);
    }
    linkType = value;
  }

  function convertMailtoDestinationToEmail(value: string) {
    const parts = parseMailto(value);
    emailTo = parts.to;
    emailSubject = parts.subject;
    emailBody = parts.body;
    emailCc = parts.cc;
    emailBcc = parts.bcc;
    showEmailCcBcc = !!(parts.cc || parts.bcc);
    destinationUrl = "";
    linkType = "email";
  }

  function handleDestinationInput(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    if (linkType === "web" && !isTemplate && isMailto(input.value)) {
      convertMailtoDestinationToEmail(input.value);
    }
  }

  // Suggest a title for email links: the subject if present, otherwise the
  // first recipient. Runs while the title is still auto-managed; once the user
  // edits the title field (see the input's oninput), hasUserEnteredTitle stays
  // true and this stops — including if they deliberately blank it out.
  $effect(() => {
    if (linkType === "email" && !isEditMode && !hasUserEnteredTitle) {
      const suggested =
        emailSubject.trim() || emailTo.split(",")[0]?.trim() || "";
      title = suggested;
      autoTitle = suggested;
    }
  });
</script>

{#if isOpen}
  <div
    class="fixed inset-0 bg-black/50 flex items-center justify-center z-50 p-4"
    use:backdropClose={handleClose}
  >
    <div
      class="bg-white rounded-2xl shadow-2xl max-w-2xl w-full max-h-[90vh] overflow-y-auto"
      onclick={(e) => e.stopPropagation()}
      role="dialog"
      aria-modal="true"
      aria-labelledby="modal-title"
      tabindex="0"
      onkeydown={(e) => e.key === "Escape" && handleClose()}
    >
      <!-- Modal Header -->
      <div
        class="border-b border-gray-200 px-6 py-4 flex justify-between items-center"
      >
        <h2 id="modal-title" class="text-xl font-semibold text-gray-900">
          {modalTitle}
        </h2>
        <button
          onclick={handleClose}
          disabled={loading}
          class="text-gray-400 hover:text-gray-600 transition-colors disabled:opacity-50"
          aria-label="Close modal"
        >
          <svg
            class="w-6 h-6"
            fill="none"
            stroke="currentColor"
            viewBox="0 0 24 24"
          >
            <path
              stroke-linecap="round"
              stroke-linejoin="round"
              stroke-width="2"
              d="M6 18L18 6M6 6l12 12"
            />
          </svg>
        </button>
      </div>

      <!-- Modal Body -->
      <form onsubmit={handleSubmit} class="px-6 py-6 space-y-6">
        {#if error}
          <div
            class="bg-red-50 border border-red-200 text-red-700 px-4 py-3 rounded-lg text-sm"
          >
            {error}
          </div>
        {/if}

        <!-- Link Type Selector -->
        <div>
          <span class="block text-sm font-medium text-gray-700 mb-2"
            >Link type</span
          >
          <div
            class="inline-flex rounded-lg border border-gray-300 bg-gray-50 p-0.5"
            role="group"
          >
            <button
              type="button"
              onclick={() => setLinkType("web")}
              disabled={loading}
              class="flex items-center gap-1.5 px-4 py-1.5 text-sm font-medium rounded-md transition-colors {linkType ===
              'web'
                ? 'bg-white text-orange-600 shadow-sm'
                : 'text-gray-500 hover:text-gray-700'}"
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
                  d="M21 12a9 9 0 01-9 9m9-9a9 9 0 00-9-9m9 9H3m9 9a9 9 0 01-9-9m9 9c1.657 0 3-4.03 3-9s-1.343-9-3-9m0 18c-1.657 0-3-4.03-3-9s1.343-9 3-9m-9 9a9 9 0 019-9"
                />
              </svg>
              Web
            </button>
            <button
              type="button"
              onclick={() => setLinkType("email")}
              disabled={loading}
              class="flex items-center gap-1.5 px-4 py-1.5 text-sm font-medium rounded-md transition-colors {linkType ===
              'email'
                ? 'bg-white text-orange-600 shadow-sm'
                : 'text-gray-500 hover:text-gray-700'}"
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
                  d="M3 8l7.89 5.26a2 2 0 002.22 0L21 8M5 19h14a2 2 0 002-2V7a2 2 0 00-2-2H5a2 2 0 00-2 2v10a2 2 0 002 2z"
                />
              </svg>
              Email
            </button>
          </div>
        </div>

        {#if linkType === "web"}
          <!-- Destination Mode -->
          <fieldset>
            <legend class="block text-sm font-medium text-gray-700 mb-2">
              Destination mode
            </legend>
            <div class="grid grid-cols-2 gap-2">
              <label
                class="flex items-start gap-3 rounded-lg border p-3 cursor-pointer transition-colors {isTemplate
                  ? 'border-gray-200 bg-white'
                  : 'border-orange-500 bg-orange-50'}"
              >
                <input
                  type="radio"
                  name="destination-mode"
                  checked={!isTemplate}
                  onchange={() => setTemplateMode(false)}
                  disabled={loading}
                  class="mt-0.5 h-4 w-4 text-orange-600 focus:ring-orange-500"
                />
                <span>
                  <span class="block text-sm font-medium text-gray-900"
                    >Normal</span
                  >
                  <span class="block text-xs text-gray-500"
                    >A fixed destination URL</span
                  >
                </span>
              </label>
              <label
                class="flex items-start gap-3 rounded-lg border p-3 transition-colors {isTemplate
                  ? 'border-orange-500 bg-orange-50'
                  : 'border-gray-200 bg-white'} {!isProOrAbove
                  ? 'cursor-not-allowed opacity-60'
                  : 'cursor-pointer'}"
              >
                <input
                  type="radio"
                  name="destination-mode"
                  checked={isTemplate}
                  onchange={() => setTemplateMode(true)}
                  disabled={loading || !isProOrAbove}
                  class="mt-0.5 h-4 w-4 text-orange-600 focus:ring-orange-500"
                />
                <span>
                  <span
                    class="flex items-center gap-2 text-sm font-medium text-gray-900"
                  >
                    Template
                    <span
                      class="px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide bg-orange-100 text-orange-700 rounded"
                      >Pro</span
                    >
                  </span>
                  <span class="block text-xs text-gray-500"
                    >Render from each visitor request</span
                  >
                </span>
              </label>
            </div>
          </fieldset>

          <!-- Destination URL -->
          <div>
            <label
              for="destination-url"
              class="block text-sm font-medium text-gray-700 mb-2"
            >
              {isTemplate ? "Destination Template" : "Destination URL"}
              <span class="text-red-500">*</span>
            </label>
            {#if isTemplate}
              <textarea
                id="destination-url"
                bind:value={destinationUrl}
                required
                rows="5"
                spellcheck="false"
                aria-invalid={templateSourceByteCount >
                  TEMPLATE_SOURCE_MAX_BYTES}
                aria-describedby="destination-template-byte-count"
                placeholder={"https://example.com/search?q={{ request.query.q | urlencode }}"}
                class="w-full resize-y rounded-lg border border-gray-300 px-4 py-2 font-mono text-sm leading-6 focus:border-transparent focus:ring-2 focus:ring-orange-500 disabled:bg-gray-100"
                disabled={loading}
              ></textarea>
              <div
                id="destination-template-byte-count"
                class="mt-1 flex items-center justify-between gap-3 text-xs"
              >
                <span class="text-gray-500">
                  Multiline source is preserved; use whitespace control for
                  formatting-only line breaks.
                </span>
                <span
                  class={templateSourceByteCount > TEMPLATE_SOURCE_MAX_BYTES
                    ? "font-semibold text-red-600"
                    : "text-gray-500"}
                >
                  {templateSourceByteCount}/{TEMPLATE_SOURCE_MAX_BYTES} UTF-8 bytes
                </span>
              </div>
              {#if templateSourceByteCount > TEMPLATE_SOURCE_MAX_BYTES}
                <p class="mt-1 text-xs font-medium text-red-600">
                  Template source exceeds the server-side size limit.
                </p>
              {/if}
            {:else}
              <input
                id="destination-url"
                type="url"
                bind:value={destinationUrl}
                oninput={handleDestinationInput}
                required
                placeholder="https://example.com/very/long/url"
                class="w-full px-4 py-2 border border-gray-300 rounded-lg focus:ring-2 focus:ring-orange-500 focus:border-transparent"
                disabled={loading}
              />
            {/if}
            {#if isTemplate}
              <div
                class="mt-3 overflow-hidden rounded-xl border border-gray-200 bg-gray-50"
              >
                <div class="border-b border-gray-200 bg-white px-4 py-3">
                  <div class="flex items-center justify-between gap-3">
                    <div class="flex items-center gap-2">
                      <svg
                        class="h-4 w-4 shrink-0 text-indigo-600"
                        viewBox="0 0 20 20"
                        fill="currentColor"
                        aria-hidden="true"
                      >
                        <path
                          fill-rule="evenodd"
                          d="M4.25 2A2.25 2.25 0 0 0 2 4.25v11.5A2.25 2.25 0 0 0 4.25 18h11.5A2.25 2.25 0 0 0 18 15.75V4.25A2.25 2.25 0 0 0 15.75 2H4.25Zm3.28 4.22a.75.75 0 0 1 0 1.06L4.81 10l2.72 2.72a.75.75 0 0 1-1.06 1.06l-3.25-3.25a.75.75 0 0 1 0-1.06l3.25-3.25a.75.75 0 0 1 1.06 0Zm2.22 6.53a.75.75 0 0 1 .75-.75h5a.75.75 0 0 1 0 1.5h-5a.75.75 0 0 1-.75-.75Z"
                          clip-rule="evenodd"
                        />
                      </svg>
                      <p class="text-sm font-semibold text-gray-900">
                        MiniJinja template
                      </p>
                    </div>
                    <a
                      href={TEMPLATE_DOCS_URL}
                      target="_blank"
                      rel="noopener noreferrer"
                      class="inline-flex shrink-0 items-center gap-1 text-xs font-medium text-indigo-600 hover:text-indigo-800 hover:underline"
                    >
                      Template guide
                      <svg
                        class="h-3.5 w-3.5"
                        viewBox="0 0 20 20"
                        fill="currentColor"
                        aria-hidden="true"
                      >
                        <path
                          d="M11 3.75A.75.75 0 0 1 11.75 3h4.5a.75.75 0 0 1 .75.75v4.5a.75.75 0 0 1-1.5 0V5.56l-6.97 6.97a.75.75 0 0 1-1.06-1.06l6.97-6.97h-2.69a.75.75 0 0 1-.75-.75Z"
                        />
                        <path
                          d="M4.75 5A1.75 1.75 0 0 0 3 6.75v8.5C3 16.216 3.784 17 4.75 17h8.5A1.75 1.75 0 0 0 15 15.25v-4.5a.75.75 0 0 0-1.5 0v4.5a.25.25 0 0 1-.25.25h-8.5a.25.25 0 0 1-.25-.25v-8.5a.25.25 0 0 1 .25-.25h4.5a.75.75 0 0 0 0-1.5h-4.5Z"
                        />
                      </svg>
                      <span class="sr-only">(opens in a new tab)</span>
                    </a>
                  </div>
                  <p class="mt-1 text-xs leading-5 text-gray-600">
                    Build a destination using data from each visitor request.
                    Inline expressions, scalar values, comparisons, boolean
                    operators, and if/for/set blocks can be combined with the
                    supported functions, tests, and filters below. Unsupported
                    MiniJinja features are rejected when saving.
                  </p>
                  <code
                    class="mt-2 block overflow-x-auto rounded-lg bg-gray-900 px-3 py-2 font-mono text-xs leading-5 text-gray-100"
                    >{"https://example.com/search?q={{ request.query.q | default('') | urlencode }}"}</code
                  >
                  {#if !templateDynamicHostsEnabled}
                    <p class="mt-2 text-xs leading-5 text-amber-700">
                      Dynamic template hosts are disabled on this instance.
                      Start each template with a fixed HTTP/HTTPS origin;
                      expressions may appear after the first '/', '?', or '#'.
                      Instance admins control this policy in Instance Settings.
                    </p>
                  {/if}
                </div>

                <div class="space-y-4 px-4 py-3">
                  <details
                    class="group overflow-hidden rounded-lg border border-gray-200 bg-white"
                  >
                    <summary
                      class="flex cursor-pointer list-none items-center justify-between gap-3 px-3 py-2.5 marker:content-none"
                    >
                      <span
                        class="text-[11px] font-semibold uppercase tracking-wide text-gray-600"
                      >
                        Available data
                      </span>
                      <span class="flex items-center gap-2">
                        <span class="text-[11px] text-gray-400"
                          >{TEMPLATE_VARIABLES.length} fields</span
                        >
                        <svg
                          class="h-4 w-4 text-gray-400 transition-transform group-open:rotate-180"
                          viewBox="0 0 20 20"
                          fill="currentColor"
                          aria-hidden="true"
                        >
                          <path
                            fill-rule="evenodd"
                            d="M5.22 7.22a.75.75 0 0 1 1.06 0L10 10.94l3.72-3.72a.75.75 0 1 1 1.06 1.06l-4.25 4.25a.75.75 0 0 1-1.06 0L5.22 8.28a.75.75 0 0 1 0-1.06Z"
                            clip-rule="evenodd"
                          />
                        </svg>
                      </span>
                    </summary>
                    <div
                      class="grid gap-1.5 border-t border-gray-100 bg-gray-50 p-2.5 sm:grid-cols-2"
                    >
                      {#each TEMPLATE_VARIABLES as templateVariable (templateVariable.name)}
                        <div
                          class="min-w-0 rounded-lg border border-gray-200 bg-white px-2.5 py-2"
                        >
                          <code
                            class="block font-mono text-[11px] font-semibold text-indigo-700"
                            >{templateVariable.name}</code
                          >
                          <code
                            class="mt-0.5 block overflow-hidden text-ellipsis whitespace-nowrap font-mono text-[10px] text-gray-500"
                            title={templateVariable.example}
                            >{templateVariable.example}</code
                          >
                        </div>
                      {/each}
                    </div>
                  </details>

                  <div class="grid gap-3 sm:grid-cols-2">
                    <div>
                      <div class="flex items-center gap-2">
                        <p
                          class="text-[11px] font-semibold uppercase tracking-wide text-gray-500"
                        >
                          Functions &amp; tests
                        </p>
                        <a
                          href={TEMPLATE_DOCS_URL}
                          target="_blank"
                          rel="noopener noreferrer"
                          class="text-[11px] font-medium text-emerald-700 hover:underline"
                        >
                          Supported subset
                          <span class="sr-only"
                            >functions (opens in a new tab)</span
                          >
                        </a>
                      </div>
                      <div class="mt-2 flex flex-wrap gap-1.5">
                        {#each [...TEMPLATE_FUNCTIONS, ...TEMPLATE_TESTS] as templateFunction (templateFunction.name)}
                          <a
                            href={TEMPLATE_DOCS_URL}
                            target="_blank"
                            rel="noopener noreferrer"
                            class="rounded-md border border-gray-200 bg-white px-1.5 py-1 font-mono text-[11px] text-emerald-700 hover:border-emerald-300 hover:bg-emerald-50 hover:underline"
                            title={`Read the supported-subset documentation for ${templateFunction.name}`}
                          >
                            {templateFunction.name}
                            <span class="sr-only">(opens in a new tab)</span>
                          </a>
                        {/each}
                      </div>
                    </div>
                    <div>
                      <div class="flex items-center gap-2">
                        <p
                          class="text-[11px] font-semibold uppercase tracking-wide text-gray-500"
                        >
                          Filters
                        </p>
                        <a
                          href={TEMPLATE_DOCS_URL}
                          target="_blank"
                          rel="noopener noreferrer"
                          class="text-[11px] font-medium text-violet-700 hover:underline"
                        >
                          Supported subset
                          <span class="sr-only"
                            >filters (opens in a new tab)</span
                          >
                        </a>
                      </div>
                      <div class="mt-2 flex flex-wrap gap-1.5">
                        {#each TEMPLATE_FILTERS as templateFilter (templateFilter.name)}
                          <a
                            href={TEMPLATE_DOCS_URL}
                            target="_blank"
                            rel="noopener noreferrer"
                            class="rounded-md border border-gray-200 bg-white px-1.5 py-1 font-mono text-[11px] text-violet-700 hover:border-violet-300 hover:bg-violet-50 hover:underline"
                            title={`Read the supported-subset documentation for ${templateFilter.name}`}
                          >
                            {templateFilter.name}
                            <span class="sr-only">(opens in a new tab)</span>
                          </a>
                        {/each}
                      </div>
                    </div>
                  </div>

                  <div class="flex items-start gap-2 text-xs text-amber-800">
                    <svg
                      class="mt-0.5 h-4 w-4 shrink-0 text-amber-500"
                      viewBox="0 0 20 20"
                      fill="currentColor"
                      aria-hidden="true"
                    >
                      <path
                        fill-rule="evenodd"
                        d="M8.485 2.495c.673-1.167 2.357-1.167 3.03 0l6.28 10.88c.673 1.166-.17 2.625-1.515 2.625H3.72c-1.347 0-2.188-1.459-1.515-2.625l6.28-10.88ZM10 6a.75.75 0 0 1 .75.75v3.5a.75.75 0 0 1-1.5 0v-3.5A.75.75 0 0 1 10 6Zm0 7a1 1 0 1 0 0-2 1 1 0 0 0 0 2Z"
                        clip-rule="evenodd"
                      />
                    </svg>
                    <p class="leading-5">
                      Apply <code
                        class="rounded bg-amber-100 px-1 py-0.5 font-mono font-medium"
                        >urlencode</code
                      > to request values used in URLs.
                    </p>
                  </div>
                </div>
              </div>
            {/if}
          </div>
        {:else}
          <!-- Email Composer -->
          <div class="space-y-4">
            <!-- To -->
            <div>
              <label
                for="email-to"
                class="block text-sm font-medium text-gray-700 mb-2"
              >
                To
              </label>
              <input
                id="email-to"
                type="text"
                bind:value={emailTo}
                placeholder="hello@example.com, sales@example.com"
                class="w-full px-4 py-2 border border-gray-300 rounded-lg focus:ring-2 focus:ring-orange-500 focus:border-transparent"
                disabled={loading}
              />
              <p class="text-xs text-gray-500 mt-1">
                Separate multiple addresses with commas
              </p>
            </div>

            <!-- Cc / Bcc -->
            {#if showEmailCcBcc}
              <div>
                <label
                  for="email-cc"
                  class="block text-sm font-medium text-gray-700 mb-2"
                >
                  Cc
                </label>
                <input
                  id="email-cc"
                  type="text"
                  bind:value={emailCc}
                  placeholder="cc@example.com"
                  class="w-full px-4 py-2 border border-gray-300 rounded-lg focus:ring-2 focus:ring-orange-500 focus:border-transparent"
                  disabled={loading}
                />
              </div>
              <div>
                <label
                  for="email-bcc"
                  class="block text-sm font-medium text-gray-700 mb-2"
                >
                  Bcc
                </label>
                <input
                  id="email-bcc"
                  type="text"
                  bind:value={emailBcc}
                  placeholder="bcc@example.com"
                  class="w-full px-4 py-2 border border-gray-300 rounded-lg focus:ring-2 focus:ring-orange-500 focus:border-transparent"
                  disabled={loading}
                />
              </div>
            {:else}
              <button
                type="button"
                onclick={() => (showEmailCcBcc = true)}
                disabled={loading}
                class="text-sm font-medium text-orange-600 hover:text-orange-700 hover:underline"
              >
                + Add Cc/Bcc
              </button>
            {/if}

            <!-- Subject -->
            <div>
              <label
                for="email-subject"
                class="block text-sm font-medium text-gray-700 mb-2"
              >
                Subject
              </label>
              <input
                id="email-subject"
                type="text"
                bind:value={emailSubject}
                placeholder="Question about your services"
                class="w-full px-4 py-2 border border-gray-300 rounded-lg focus:ring-2 focus:ring-orange-500 focus:border-transparent"
                disabled={loading}
              />
            </div>

            <!-- Body -->
            <div>
              <label
                for="email-body"
                class="block text-sm font-medium text-gray-700 mb-2"
              >
                Body
              </label>
              <textarea
                id="email-body"
                bind:value={emailBody}
                rows="3"
                placeholder="Pre-filled message body…"
                class="w-full px-4 py-2 border border-gray-300 rounded-lg focus:ring-2 focus:ring-orange-500 focus:border-transparent"
                disabled={loading}
              ></textarea>
            </div>
          </div>
        {/if}

        <!-- Domain Selection -->
        {#if activeDomains.length > 0 || (isEditMode && link?.custom_domain)}
          <div>
            <label
              for="link-domain"
              class="block text-sm font-medium text-gray-700 mb-2"
            >
              Domain
            </label>
            {#if isEditMode}
              <div class="flex items-center gap-2">
                <span
                  class="inline-flex items-center px-3 py-2 rounded-lg text-sm bg-gray-100 text-gray-700 border border-gray-300 font-mono"
                >
                  {link?.custom_domain ?? "Default domain"}
                </span>
                <span class="text-xs text-gray-500"
                  >Domain cannot be changed after creation</span
                >
              </div>
            {:else}
              <select
                id="link-domain"
                bind:value={selectedDomain}
                disabled={loading}
                class="w-full px-4 py-2 border border-gray-300 rounded-lg focus:ring-2 focus:ring-orange-500 focus:border-transparent disabled:bg-gray-100 disabled:cursor-not-allowed"
              >
                <option value="">Default domain</option>
                {#each activeDomains as domain (domain.id)}
                  <option value={domain.hostname}>{domain.hostname}</option>
                {/each}
              </select>
              <p class="text-xs text-gray-500 mt-1">
                Domain is locked after creation
              </p>
            {/if}
          </div>
        {/if}

        <!-- Short Code -->
        <div>
          <label
            for="short-code"
            class="block text-sm font-medium text-gray-700 mb-2 flex items-center gap-2"
          >
            {#if isEditMode}
              Short Code (Read-only)
            {:else}
              Custom Short Code (Optional)
              {#if !allowCustomShortCode}
                <svg
                  class="w-4 h-4 text-gray-400"
                  fill="none"
                  stroke="currentColor"
                  viewBox="0 0 24 24"
                >
                  <path
                    stroke-linecap="round"
                    stroke-linejoin="round"
                    stroke-width="2"
                    d="M12 15v2m-6 4h12a2 2 0 002-2v-6a2 2 0 00-2-2H6a2 2 0 00-2 2v6a2 2 0 002 2zm10-10V7a4 4 0 00-8 0v4h8z"
                  />
                </svg>
              {/if}
            {/if}
          </label>
          <input
            id="short-code"
            type="text"
            bind:value={shortCode}
            disabled={isEditMode || loading || !allowCustomShortCode}
            minlength={minShortCodeLength}
            maxlength={maxShortCodeLength}
            placeholder={isEditMode
              ? ""
              : allowCustomShortCode
                ? "my-link"
                : "Available on Pro"}
            class="w-full px-4 py-2 border border-gray-300 rounded-lg focus:ring-2 focus:ring-orange-500 focus:border-transparent disabled:bg-gray-100 disabled:cursor-not-allowed"
          />
          <p class="text-xs text-gray-500 mt-1">
            {#if isEditMode}
              Short codes cannot be changed after creation
            {:else if !allowCustomShortCode}
              <a
                href="/pricing"
                class="text-orange-600 hover:text-orange-700 hover:underline"
                >Upgrade to Pro</a
              > to use custom short codes
            {:else}
              {minShortCodeLength}-{maxShortCodeLength} characters (letters, numbers,
              hyphens, forward slashes). Leave empty for auto-generated code
            {/if}
          </p>
        </div>

        <!-- Title -->
        <div>
          <label
            for="title"
            class="block text-sm font-medium text-gray-700 mb-2"
          >
            Title (Optional)
          </label>
          <input
            id="title"
            type="text"
            bind:value={title}
            oninput={(e) => {
              if (e.currentTarget.value !== autoTitle)
                hasUserEnteredTitle = true;
            }}
            placeholder="My Awesome Link"
            maxlength="200"
            class="w-full px-4 py-2 border border-gray-300 rounded-lg focus:ring-2 focus:ring-orange-500 focus:border-transparent disabled:bg-gray-100 disabled:cursor-not-allowed"
            disabled={loading || isFetchingTitle}
          />
          {#if isFetchingTitle && !isEditMode}
            <p class="text-xs text-gray-500 mt-1 flex items-center gap-1">
              <svg class="animate-spin h-3 w-3" fill="none" viewBox="0 0 24 24">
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
                  d="M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4zm2 5.291A7.962 7.962 0 014 12H0c0 3.042 1.135 5.824 3 7.938l3-2.647z"
                ></path>
              </svg>
              Fetching title...
            </p>
          {:else if hasUserEnteredTitle}
            <p class="text-xs text-gray-500 mt-1">Custom title entered</p>
          {:else if !isEditMode && linkType === "web" && !isTemplate}
            <p class="text-xs text-gray-500 mt-1">
              Title will be fetched automatically
            </p>
          {:else if !isEditMode && linkType === "web"}
            <p class="text-xs text-gray-500 mt-1">
              Title will not be fetched for template links
            </p>
          {:else if !isEditMode}
            <p class="text-xs text-gray-500 mt-1">
              Suggested from the subject or recipient — edit or clear to
              customise
            </p>
          {:else}
            <p class="text-xs text-gray-500 mt-1">Edit title manually</p>
          {/if}
        </div>

        <!-- Redirect Type (web links only) -->
        {#if linkType === "web"}
          <div>
            <label
              for="redirect-type"
              class="block text-sm font-medium text-gray-700 mb-2 flex items-center gap-2"
            >
              Redirect Type
              {#if !isProOrAbove}
                <span
                  class="px-2 py-0.5 text-xs font-medium bg-orange-100 text-orange-700 rounded-full"
                  >Pro</span
                >
              {/if}
            </label>
            <select
              id="redirect-type"
              bind:value={redirectType}
              disabled={loading || !isProOrAbove || isTemplate}
              class="w-full px-4 py-2 border border-gray-300 rounded-lg focus:ring-2 focus:ring-orange-500 focus:border-transparent disabled:bg-gray-100 disabled:cursor-not-allowed"
            >
              <option value="301">301 - Permanent (SEO Optimized)</option>
              {#if isProOrAbove}
                <option value="307">307 - Temporary (Better Tracking)</option>
              {/if}
            </select>
            <p class="text-xs text-gray-500 mt-1">
              {#if isTemplate}
                Template links always use temporary 307 redirects to prevent
                caching visitor-specific destinations.
              {:else if !isProOrAbove}
                <a
                  href="/pricing"
                  class="text-orange-600 hover:text-orange-700 hover:underline"
                  >Upgrade to Pro</a
                > to use temporary redirects (307)
              {:else}
                301 for SEO benefits, 307 to avoid browser caching
              {/if}
            </p>
          </div>
        {/if}

        <!-- Expiration Date -->
        <div>
          <label
            for="expires-at"
            class="block text-sm font-medium text-gray-700 mb-2"
          >
            Expiration Date (Optional)
          </label>
          <div class="flex gap-2">
            <input
              id="expires-at"
              type="datetime-local"
              bind:value={expiresAt}
              class="flex-1 px-4 py-2 border border-gray-300 rounded-lg focus:ring-2 focus:ring-orange-500 focus:border-transparent"
              disabled={loading}
            />
            {#if isEditMode && link?.expires_at}
              <button
                type="button"
                onclick={() => (expiresAt = "")}
                class="px-3 py-2 text-sm text-gray-600 bg-gray-100 hover:bg-gray-200 rounded-lg"
                disabled={loading}
              >
                Clear
              </button>
            {/if}
          </div>
          <p class="text-xs text-gray-500 mt-1">
            Leave empty for links that never expire
          </p>
        </div>

        <!-- Tags -->
        <div>
          <p class="block text-sm font-medium text-gray-700 mb-2">
            Tags (Optional)
          </p>
          <TagInput
            bind:tags
            {availableTags}
            placeholder="Add tags..."
            disabled={loading}
            maxTags={usage?.limits.max_tags ?? null}
            currentTagsCount={usage?.usage.tags_count ?? 0}
          />
        </div>

        <!-- Advanced routing options apply to web links only -->
        {#if linkType === "web"}
          <!-- Pro Features: UTM Builder + Query Forwarding -->
          {#if allowUtmParameters || allowQueryForwarding}
            <!-- UTM Builder -->
            {#if allowUtmParameters}
              <div class="border border-gray-200 rounded-lg overflow-hidden">
                <button
                  type="button"
                  class="w-full flex items-center justify-between px-4 py-3 bg-gray-50 hover:bg-gray-100 transition-colors text-sm font-medium text-gray-700"
                  onclick={() => (showUtmBuilder = !showUtmBuilder)}
                  disabled={loading}
                >
                  <span class="flex items-center gap-2">
                    <svg
                      class="w-4 h-4 text-indigo-500"
                      fill="none"
                      stroke="currentColor"
                      viewBox="0 0 24 24"
                    >
                      <path
                        stroke-linecap="round"
                        stroke-linejoin="round"
                        stroke-width="2"
                        d="M7 7h.01M7 3h5c.512 0 1.024.195 1.414.586l7 7a2 2 0 010 2.828l-7 7a2 2 0 01-2.828 0l-7-7A1.994 1.994 0 013 12V7a4 4 0 014-4z"
                      />
                    </svg>
                    UTM Parameters
                    {#if hasUtmParams}
                      <span
                        class="bg-indigo-100 text-indigo-700 text-xs px-2 py-0.5 rounded-full"
                        >active</span
                      >
                    {/if}
                  </span>
                  <svg
                    class="w-4 h-4 text-gray-400 transition-transform {showUtmBuilder
                      ? 'rotate-180'
                      : ''}"
                    fill="none"
                    stroke="currentColor"
                    viewBox="0 0 24 24"
                  >
                    <path
                      stroke-linecap="round"
                      stroke-linejoin="round"
                      stroke-width="2"
                      d="M19 9l-7 7-7-7"
                    />
                  </svg>
                </button>
                {#if showUtmBuilder}
                  <div class="p-4 space-y-3 border-t border-gray-200">
                    <p class="text-xs text-gray-500 mb-4">
                      Appended to the destination URL on every redirect.
                    </p>
                    <div class="space-y-3">
                      <!-- Source -->
                      <div class="flex items-center gap-3">
                        <div
                          class="w-8 h-8 rounded-lg bg-gray-100 flex items-center justify-center flex-shrink-0"
                        >
                          <svg
                            class="w-4 h-4 text-gray-600"
                            fill="none"
                            stroke="currentColor"
                            viewBox="0 0 24 24"
                          >
                            <path
                              stroke-linecap="round"
                              stroke-linejoin="round"
                              stroke-width="2"
                              d="M13 16h-1v-4h-1m1-4h.01M21 12a9 9 0 11-18 0 9 9 0 0118 0z"
                            />
                          </svg>
                        </div>
                        <label
                          for="modal-utm-source"
                          class="text-sm font-medium text-gray-700 w-20 flex-shrink-0"
                          >Source</label
                        >
                        <input
                          type="text"
                          id="modal-utm-source"
                          bind:value={utmSource}
                          placeholder="e.g. newsletter"
                          disabled={loading}
                          class="flex-1 px-3 py-2 border border-gray-300 rounded-md focus:ring-2 focus:ring-indigo-500 focus:border-transparent disabled:bg-gray-100"
                        />
                      </div>

                      <!-- Medium -->
                      <div class="flex items-center gap-3">
                        <div
                          class="w-8 h-8 rounded-lg bg-gray-100 flex items-center justify-center flex-shrink-0"
                        >
                          <svg
                            class="w-4 h-4 text-gray-600"
                            fill="none"
                            stroke="currentColor"
                            viewBox="0 0 24 24"
                          >
                            <path
                              stroke-linecap="round"
                              stroke-linejoin="round"
                              stroke-width="2"
                              d="M7 8h10M7 12h4m1 8l-4-4H5a2 2 0 01-2-2V6a2 2 0 012-2h14a2 2 0 012 2v8a2 2 0 01-2 2h-3l-4 4z"
                            />
                          </svg>
                        </div>
                        <label
                          for="modal-utm-medium"
                          class="text-sm font-medium text-gray-700 w-20 flex-shrink-0"
                          >Medium</label
                        >
                        <input
                          type="text"
                          id="modal-utm-medium"
                          bind:value={utmMedium}
                          placeholder="e.g. email"
                          disabled={loading}
                          class="flex-1 px-3 py-2 border border-gray-300 rounded-md focus:ring-2 focus:ring-indigo-500 focus:border-transparent disabled:bg-gray-100"
                        />
                      </div>

                      <!-- Campaign -->
                      <div class="flex items-center gap-3">
                        <div
                          class="w-8 h-8 rounded-lg bg-gray-100 flex items-center justify-center flex-shrink-0"
                        >
                          <svg
                            class="w-4 h-4 text-gray-600"
                            fill="none"
                            stroke="currentColor"
                            viewBox="0 0 24 24"
                          >
                            <path
                              stroke-linecap="round"
                              stroke-linejoin="round"
                              stroke-width="2"
                              d="M11 3.055A9.001 9.001 0 1020.945 13H11V3.055z"
                            />
                            <path
                              stroke-linecap="round"
                              stroke-linejoin="round"
                              stroke-width="2"
                              d="M20.488 9H15V3.512A9.025 9.025 0 0120.488 9z"
                            />
                          </svg>
                        </div>
                        <label
                          for="modal-utm-campaign"
                          class="text-sm font-medium text-gray-700 w-20 flex-shrink-0"
                          >Campaign</label
                        >
                        <input
                          type="text"
                          id="modal-utm-campaign"
                          bind:value={utmCampaign}
                          placeholder="e.g. spring_sale"
                          disabled={loading}
                          class="flex-1 px-3 py-2 border border-gray-300 rounded-md focus:ring-2 focus:ring-indigo-500 focus:border-transparent disabled:bg-gray-100"
                        />
                      </div>

                      <!-- Term -->
                      <div class="flex items-center gap-3">
                        <div
                          class="w-8 h-8 rounded-lg bg-gray-100 flex items-center justify-center flex-shrink-0"
                        >
                          <svg
                            class="w-4 h-4 text-gray-600"
                            fill="none"
                            stroke="currentColor"
                            viewBox="0 0 24 24"
                          >
                            <path
                              stroke-linecap="round"
                              stroke-linejoin="round"
                              stroke-width="2"
                              d="M21 21l-6-6m2-5a7 7 0 11-14 0 7 7 0 0114 0z"
                            />
                          </svg>
                        </div>
                        <label
                          for="modal-utm-term"
                          class="text-sm font-medium text-gray-700 w-20 flex-shrink-0"
                          >Term</label
                        >
                        <input
                          type="text"
                          id="modal-utm-term"
                          bind:value={utmTerm}
                          placeholder="e.g. running+shoes"
                          disabled={loading}
                          class="flex-1 px-3 py-2 border border-gray-300 rounded-md focus:ring-2 focus:ring-indigo-500 focus:border-transparent disabled:bg-gray-100"
                        />
                      </div>

                      <!-- Content -->
                      <div class="flex items-center gap-3">
                        <div
                          class="w-8 h-8 rounded-lg bg-gray-100 flex items-center justify-center flex-shrink-0"
                        >
                          <svg
                            class="w-4 h-4 text-gray-600"
                            fill="none"
                            stroke="currentColor"
                            viewBox="0 0 24 24"
                          >
                            <path
                              stroke-linecap="round"
                              stroke-linejoin="round"
                              stroke-width="2"
                              d="M9 12h6m-6 4h6m2 5H7a2 2 0 01-2-2V5a2 2 0 012-2h5.586a1 1 0 01.707.293l5.414 5.414a1 1 0 01.293.707V19a2 2 0 01-2 2z"
                            />
                          </svg>
                        </div>
                        <label
                          for="modal-utm-content"
                          class="text-sm font-medium text-gray-700 w-20 flex-shrink-0"
                          >Content</label
                        >
                        <input
                          type="text"
                          id="modal-utm-content"
                          bind:value={utmContent}
                          placeholder="e.g. banner_top"
                          disabled={loading}
                          class="flex-1 px-3 py-2 border border-gray-300 rounded-md focus:ring-2 focus:ring-indigo-500 focus:border-transparent disabled:bg-gray-100"
                        />
                      </div>

                      <!-- Ref -->
                      <div class="flex items-center gap-3">
                        <div
                          class="w-8 h-8 rounded-lg bg-gray-100 flex items-center justify-center flex-shrink-0"
                        >
                          <svg
                            class="w-4 h-4 text-gray-600"
                            fill="none"
                            stroke="currentColor"
                            viewBox="0 0 24 24"
                          >
                            <path
                              stroke-linecap="round"
                              stroke-linejoin="round"
                              stroke-width="2"
                              d="M8.684 13.342C8.886 12.938 9 12.482 9 12c0-.482-.114-.938-.316-1.342m0 2.684a3 3 0 110-2.684m9.032 4.026a9.001 9.001 0 01-7.432 0m9.032-4.026A9.001 9.001 0 0112 3c-4.474 0-8.268 3.12-9.032 7.326M15 12a3 3 0 11-6 0 3 3 0 016 0z"
                            />
                          </svg>
                        </div>
                        <label
                          for="modal-utm-ref"
                          class="text-sm font-medium text-gray-700 w-20 flex-shrink-0"
                          >Referral</label
                        >
                        <input
                          type="text"
                          id="modal-utm-ref"
                          bind:value={utmRef}
                          placeholder="e.g. affiliate123"
                          disabled={loading}
                          class="flex-1 px-3 py-2 border border-gray-300 rounded-md focus:ring-2 focus:ring-indigo-500 focus:border-transparent disabled:bg-gray-100"
                        />
                      </div>
                    </div>

                    <!-- URL Preview -->
                    {#if destinationUrl && hasUtmParams}
                      <div class="px-4 pb-4">
                        <div
                          class="text-sm font-medium text-gray-700 mb-1 block"
                        >
                          URL Preview
                        </div>
                        <div
                          class="p-3 bg-gray-50 rounded-lg border border-gray-200"
                        >
                          <p class="text-xs font-mono text-gray-600 break-all">
                            {buildPreviewUrl()}
                          </p>
                        </div>
                      </div>
                    {/if}
                  </div>
                {/if}
              </div>
            {/if}

            <!-- Forward Query Params Toggle -->
            {#if allowQueryForwarding}
              <div
                class="flex items-start gap-3 p-4 border border-gray-200 rounded-lg"
              >
                <div class="flex-1">
                  <label
                    for="modal-forward-query-params"
                    class="block text-sm font-medium text-gray-700"
                  >
                    Forward visitor query parameters
                  </label>
                  <p class="text-xs text-gray-500 mt-0.5">
                    Appends query params from the short link URL to the
                    destination (e.g. <code class="bg-gray-100 px-1 rounded"
                      >?ref=tw</code
                    > passes through). Visitor params override UTM params on conflict.
                  </p>
                </div>
                <input
                  type="checkbox"
                  id="modal-forward-query-params"
                  bind:checked={forwardQueryParams}
                  disabled={loading}
                  class="mt-0.5 h-4 w-4 rounded border-gray-300 text-indigo-600 focus:ring-indigo-500"
                />
              </div>
            {/if}
          {/if}

          <!-- Show upsell if neither feature is available -->
          {#if !allowUtmParameters && !allowQueryForwarding}
            <div
              class="flex items-center gap-2 p-3 bg-gray-50 border border-dashed border-gray-300 rounded-lg text-sm text-gray-500"
            >
              <svg
                class="w-4 h-4 text-amber-500 shrink-0"
                fill="none"
                stroke="currentColor"
                viewBox="0 0 24 24"
              >
                <path
                  stroke-linecap="round"
                  stroke-linejoin="round"
                  stroke-width="2"
                  d="M13 10V3L4 14h7v7l9-11h-7z"
                />
              </svg>
              <span
                ><strong class="text-gray-700">Pro feature:</strong>
                UTM parameters &amp; query forwarding —
                <a href="/pricing" class="text-orange-600 hover:underline"
                  >Upgrade to Pro</a
                ></span
              >
            </div>
          {/if}

          <!-- Device Routing Section -->
          {#if allowDeviceRouting}
            <div class="border border-gray-200 rounded-lg overflow-hidden">
              <button
                type="button"
                class="w-full flex items-center justify-between px-4 py-3 bg-gray-50 hover:bg-gray-100 transition-colors text-sm font-medium text-gray-700"
                onclick={() => (showDeviceRouting = !showDeviceRouting)}
                disabled={loading}
              >
                <span class="flex items-center gap-2">
                  <svg
                    class="w-4 h-4 text-purple-500"
                    fill="none"
                    stroke="currentColor"
                    viewBox="0 0 24 24"
                  >
                    <path
                      stroke-linecap="round"
                      stroke-linejoin="round"
                      stroke-width="2"
                      d="M12 18h.01M8 21h8a2 2 0 002-2V5a2 2 0 00-2-2H8a2 2 0 00-2 2v14a2 2 0 002 2z"
                    />
                  </svg>
                  Device-Based Routing
                  {#if hasDeviceUrls}
                    <span
                      class="bg-purple-100 text-purple-700 text-xs px-2 py-0.5 rounded-full"
                      >active</span
                    >
                  {/if}
                </span>
                <svg
                  class="w-4 h-4 text-gray-400 transition-transform {showDeviceRouting
                    ? 'rotate-180'
                    : ''}"
                  fill="none"
                  stroke="currentColor"
                  viewBox="0 0 24 24"
                >
                  <path
                    stroke-linecap="round"
                    stroke-linejoin="round"
                    stroke-width="2"
                    d="M19 9l-7 7-7-7"
                  />
                </svg>
              </button>
              {#if showDeviceRouting}
                <div class="p-4 space-y-4 border-t border-gray-200">
                  <p class="text-xs text-gray-500">
                    Redirect visitors to different URLs based on their device
                    type. Leave empty to use the default destination URL.
                    {#if isTemplate}
                      Device destinations use the same restricted template
                      subset and size limit as the default template.
                    {/if}
                  </p>

                  <!-- iOS URL -->
                  <div class="flex items-center gap-3">
                    <div
                      class="w-8 h-8 rounded-lg bg-gray-100 flex items-center justify-center flex-shrink-0"
                    >
                      <svg
                        class="w-4 h-4 text-gray-600"
                        fill="currentColor"
                        viewBox="0 0 24 24"
                      >
                        <path
                          d="M18.71 19.5c-.83 1.24-1.71 2.45-3.05 2.47-1.34.03-1.77-.79-3.29-.79-1.53 0-2 .77-3.27.82-1.31.05-2.3-1.32-3.14-2.53C4.25 17 2.94 12.45 4.7 9.39c.87-1.52 2.43-2.48 4.12-2.51 1.28-.02 2.5.87 3.29.87.78 0 2.26-1.07 3.81-.91.65.03 2.47.26 3.64 1.98-.09.06-2.17 1.28-2.15 3.81.03 3.02 2.65 4.03 2.68 4.04-.03.07-.42 1.44-1.38 2.83M13 3.5c.73-.83 1.21-1.96 1.07-3.11-1.05.05-2.31.71-3.06 1.64-.68.84-1.21 2.19-1.06 3.28 1.18.09 2.38-.59 3.05-1.81z"
                        />
                      </svg>
                    </div>
                    <label
                      for="modal-ios-url"
                      class="text-sm font-medium text-gray-700 w-20 flex-shrink-0"
                      >iOS URL</label
                    >
                    <TemplateDestinationInput
                      id="modal-ios-url"
                      bind:value={iosUrl}
                      placeholder="https://apps.apple.com/..."
                      disabled={loading}
                      {isTemplate}
                      maxBytes={TEMPLATE_SOURCE_MAX_BYTES}
                    />
                  </div>

                  <!-- Android URL -->
                  <div class="flex items-center gap-3">
                    <div
                      class="w-8 h-8 rounded-lg bg-gray-100 flex items-center justify-center flex-shrink-0"
                    >
                      <svg
                        class="w-4 h-4 text-green-600"
                        fill="currentColor"
                        viewBox="0 0 24 24"
                      >
                        <path
                          d="M17.523 15.3414c-.5511 0-.9993-.4486-.9993-.9997s.4482-.9993.9993-.9993c.5511 0 .9993.4482.9993.9993.0001.5511-.4482.9997-.9993.9997m-11.046 0c-.5511 0-.9993-.4486-.9993-.9997s.4482-.9993.9993-.9993c.5511 0 .9993.4482.9993.9993 0 .5511-.4482.9997-.9993.9997m11.4045-6.02l1.9973-3.4592a.416.416 0 00-.1521-.5676.416.416 0 00-.5676.1521l-2.0225 3.503C15.5902 8.4797 13.8535 8.178 12 8.178c-1.8535 0-3.5902.3017-5.1367.8494L4.8408 5.5244a.416.416 0 00-.5676-.1521.416.416 0 00-.1521.5676l1.9973 3.4592C2.6889 11.1867.3432 14.6589.3432 18.6617h23.3136c0-4.0028-2.3457-7.475-5.775-9.3403"
                        />
                      </svg>
                    </div>
                    <label
                      for="modal-android-url"
                      class="text-sm font-medium text-gray-700 w-20 flex-shrink-0"
                      >Android URL</label
                    >
                    <TemplateDestinationInput
                      id="modal-android-url"
                      bind:value={androidUrl}
                      placeholder="https://play.google.com/..."
                      disabled={loading}
                      {isTemplate}
                      maxBytes={TEMPLATE_SOURCE_MAX_BYTES}
                    />
                  </div>

                  <!-- Desktop URL -->
                  <div class="flex items-center gap-3">
                    <div
                      class="w-8 h-8 rounded-lg bg-gray-100 flex items-center justify-center flex-shrink-0"
                    >
                      <svg
                        class="w-4 h-4 text-gray-600"
                        fill="none"
                        stroke="currentColor"
                        viewBox="0 0 24 24"
                      >
                        <path
                          stroke-linecap="round"
                          stroke-linejoin="round"
                          stroke-width="2"
                          d="M9.75 17L9 20l-1 1h8l-1-1-.75-3M3 13h18M5 17h14a2 2 0 002-2V5a2 2 0 00-2-2H5a2 2 0 00-2 2v10a2 2 0 002 2z"
                        />
                      </svg>
                    </div>
                    <label
                      for="modal-desktop-url"
                      class="text-sm font-medium text-gray-700 w-20 flex-shrink-0"
                      >Desktop URL</label
                    >
                    <TemplateDestinationInput
                      id="modal-desktop-url"
                      bind:value={desktopUrl}
                      placeholder="https://example.com/desktop-version"
                      disabled={loading}
                      {isTemplate}
                      maxBytes={TEMPLATE_SOURCE_MAX_BYTES}
                    />
                  </div>
                </div>
              {/if}
            </div>
          {:else}
            <!-- Device routing upsell for lower tiers -->
            <div
              class="flex items-center gap-2 p-3 bg-gray-50 border border-dashed border-gray-300 rounded-lg text-sm text-gray-500"
            >
              <svg
                class="w-4 h-4 text-purple-500 shrink-0"
                fill="none"
                stroke="currentColor"
                viewBox="0 0 24 24"
              >
                <path
                  stroke-linecap="round"
                  stroke-linejoin="round"
                  stroke-width="2"
                  d="M12 18h.01M8 21h8a2 2 0 002-2V5a2 2 0 00-2-2H8a2 2 0 00-2 2v14a2 2 0 002 2z"
                />
              </svg>
              <span
                ><strong class="text-gray-700">Business feature:</strong>
                Device-based routing —
                <a href="/pricing" class="text-orange-600 hover:underline"
                  >Upgrade to Business</a
                ></span
              >
            </div>
          {/if}
        {/if}

        <!-- Status (Edit mode only) -->
        {#if isEditMode}
          <div>
            <label
              for="status"
              class="block text-sm font-medium text-gray-700 mb-2"
            >
              Status
            </label>
            <select
              id="status"
              bind:value={status}
              disabled={loading}
              class="w-full px-4 py-2 border border-gray-300 rounded-lg focus:ring-2 focus:ring-orange-500 focus:border-transparent disabled:opacity-50"
            >
              <option value="active">Active - Link redirects normally</option>
              <option value="disabled">Disabled - Link returns 404</option>
            </select>
            <p class="text-xs text-gray-500 mt-1">
              Disabled links don't redirect but keep the short code reserved
            </p>
          </div>
        {/if}

        <!-- Action Buttons -->
        <div class="flex gap-3 pt-4">
          <button
            type="button"
            onclick={handleClose}
            disabled={loading}
            class="flex-1 px-6 py-3 border border-gray-300 rounded-lg text-gray-700 font-medium hover:bg-gray-50 transition-colors disabled:opacity-50 disabled:cursor-not-allowed"
          >
            Cancel
          </button>
          <button
            type="submit"
            disabled={loading}
            class="flex-1 px-6 py-3 bg-gradient-to-r from-orange-500 to-orange-600 text-white rounded-lg font-semibold hover:from-orange-600 hover:to-orange-700 transition-all shadow-sm hover:shadow-md disabled:opacity-50 disabled:cursor-not-allowed"
          >
            {loading
              ? "Saving..."
              : isEditMode
                ? "Save Changes"
                : "Create Short Link"}
          </button>
        </div>
      </form>
    </div>
  </div>
{/if}
