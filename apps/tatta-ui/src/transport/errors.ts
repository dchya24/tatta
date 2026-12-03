import type { TattaError } from "./types";

const KIND_LABEL: Record<string, string> = {
  invalid_input: "Input tidak valid",
  invalid_clip: "Klip tidak valid",
  external_tool: "Binary eksternal bermasalah",
  ai: "Provider AI",
  io: "I/O",
  cancelled: "Dibatalkan",
};

export function isTattaError(e: unknown): e is TattaError {
  return typeof e === "object" && e !== null && typeof (e as TattaError).kind === "string";
}

/** Mengubah error apa pun (TattaError dari Rust, Error, string) menjadi teks untuk pengguna. */
export function describeError(e: unknown): string {
  if (isTattaError(e)) {
    const label = KIND_LABEL[e.kind] ?? e.kind;
    return e.message ? `${label}: ${e.message}` : label;
  }
  if (e instanceof Error) return e.message;
  if (typeof e === "string") return e;
  return "Terjadi kesalahan yang tidak diketahui";
}

/** Membungkus error apa pun menjadi `TattaError` agar UI punya satu bentuk. */
export function toTattaError(e: unknown): TattaError {
  return isTattaError(e) ? e : { kind: "io", message: describeError(e) };
}
