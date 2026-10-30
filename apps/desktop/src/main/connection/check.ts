export const MAX_MESSAGE_BYTES = 8 * 1024 * 1024;

export type Problem = "not_text" | "too_large" | "not_json" | "not_an_object" | "no_method_or_id";

export function checkMessage(data: unknown): Problem | null {
  if (typeof data !== "string") {
    return "not_text";
  }
  if (Buffer.byteLength(data, "utf8") > MAX_MESSAGE_BYTES) {
    return "too_large";
  }
  let value: unknown;
  try {
    value = JSON.parse(data);
  } catch {
    return "not_json";
  }
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return "not_an_object";
  }
  const named = "method" in value && typeof value.method === "string";
  return named || "id" in value ? null : "no_method_or_id";
}
