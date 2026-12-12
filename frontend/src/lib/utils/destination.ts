import { isMailto, parseMailto } from "#lib/utils/mailto.ts";

function firstRecipient(list: string): string {
  return list.split(",")[0]?.trim() ?? "";
}

function firstAnyRecipient(mailtoUrl: string): string {
  const parts = parseMailto(mailtoUrl);
  return (
    firstRecipient(parts.to) ||
    firstRecipient(parts.cc) ||
    firstRecipient(parts.bcc)
  );
}

export function destinationDomain(destination: string): string | null {
  const trimmed = destination.trim();
  if (!trimmed) return null;

  if (isMailto(trimmed)) {
    const recipient = firstAnyRecipient(trimmed);
    const atIndex = recipient.lastIndexOf("@");
    if (atIndex < 0) return null;

    const domain = recipient
      .slice(atIndex + 1)
      .trim()
      .toLowerCase();
    return domain || null;
  }

  try {
    const hostname = new URL(trimmed).hostname.trim().toLowerCase();
    return hostname || null;
  } catch {
    return null;
  }
}

export function destinationLabel(destination: string): string {
  const trimmed = destination.trim();
  if (!trimmed) return destination;

  if (isMailto(trimmed)) {
    return firstAnyRecipient(trimmed) || "email";
  }

  try {
    const hostname = new URL(trimmed).hostname;
    return hostname ? hostname.replace(/^www\./, "") : destination;
  } catch {
    return destination;
  }
}
