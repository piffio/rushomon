<script lang="ts">
  let {
    value = $bindable(""),
    id,
    placeholder,
    disabled = false,
    isTemplate = false,
    maxBytes = 4096
  }: {
    value?: string;
    id: string;
    placeholder: string;
    disabled?: boolean;
    isTemplate?: boolean;
    maxBytes?: number;
  } = $props();

  const utf8Encoder = new TextEncoder();
  const byteCount = $derived(utf8Encoder.encode(value.trim()).length);
  const overLimit = $derived(byteCount > maxBytes);
</script>

<div class="flex-1">
  {#if isTemplate}
    <textarea
      {id}
      bind:value
      rows="3"
      spellcheck="false"
      aria-invalid={overLimit}
      aria-describedby={`${id}-byte-count`}
      {placeholder}
      class="w-full resize-y rounded-md border border-gray-300 px-3 py-2 font-mono text-xs leading-5 focus:border-transparent focus:ring-2 focus:ring-purple-500 disabled:bg-gray-100"
      {disabled}
    ></textarea>
    <div id={`${id}-byte-count`} class="mt-1 flex justify-end text-[11px]">
      <span class={overLimit ? "font-semibold text-red-600" : "text-gray-500"}>
        {byteCount}/{maxBytes} UTF-8 bytes
      </span>
    </div>
  {:else}
    <input
      type="url"
      {id}
      bind:value
      {placeholder}
      {disabled}
      class="w-full px-3 py-2 border border-gray-300 rounded-md focus:ring-2 focus:ring-purple-500 focus:border-transparent disabled:bg-gray-100"
    />
  {/if}
</div>
