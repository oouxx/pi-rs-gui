import { convertFileSrc } from "@tauri-apps/api/core";

export interface ImageSourceBlock {
  path?: string;
  data?: string;
  mimeType?: string;
}

/**
 * `src` for an image block.
 *
 * Images the backend spilled to disk carry a `path` and are loaded through the
 * Tauri asset protocol, so their bytes never enter the webview heap. Inline
 * base64 is still supported for optimistic bubbles and for a payload whose
 * spill failed.
 */
export function imageSrc(block: ImageSourceBlock): string {
  if (block.path) {
    try {
      return convertFileSrc(block.path);
    } catch {
      return "";
    }
  }
  const data = block.data ?? "";
  if (!data) return "";
  return data.startsWith("data:")
    ? data
    : `data:${block.mimeType || "image/png"};base64,${data}`;
}
