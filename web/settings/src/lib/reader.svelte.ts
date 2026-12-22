import { api, upload } from "./api";

/** What the reader needs from the device it runs on. */
/** `extracted` says whether the text came out of a picture or recording. */
export type Opened = { name: string; text: string; extracted?: "image" | "audio" };
export type ReaderHost = {
  /** Shows the system file picker. Null when nothing was picked. */
  open?: () => Promise<Opened | null>;
  /** Extra fields for recording requests. */
  record?: Record<string, unknown>;
  save: (name: string, text: string) => Promise<string>;
  share?: (name: string, text: string) => Promise<void>;
  /** Makes an audio file of the text. Nothing is kept unless one of these is used. */
  saveAudio: (name: string, text: string) => Promise<string>;
  shareAudio?: (name: string, text: string) => Promise<void>;
  cancelAudio?: () => Promise<unknown>;
};
/** Kept outside the page so switching pages does not lose the text. */
export const reader = $state({ text: "", name: "", query: "", readOnOpen: false, making: false,
  /** A file another app shared, waiting for the page to take it. `aloud` is what the user chose there. */
  incoming: null as null | { name: string; open: () => Promise<Opened | null>; aloud: boolean } });

export const accepted = "text/*,image/*,audio/*,.txt,.md,.srt,.vtt,.csv,.log,.json";
const MAX_IMAGE_PIXELS = 12_000_000;
const MAX_TEXT_BYTES = 4 * 1024 * 1024;
const RATE = 16_000;

/** Phone photos and screenshots in any format the browser opens become one upright, bounded JPEG or PNG. */
async function imageBlob(file: Blob): Promise<Blob> {
  const image = await createImageBitmap(file);
  const scale = Math.min(1, Math.sqrt(MAX_IMAGE_PIXELS / (image.width * image.height)));
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(image.width * scale));
  canvas.height = Math.max(1, Math.round(image.height * scale));
  const context = canvas.getContext("2d")!;
  // Transparent pictures would otherwise turn black.
  context.fillStyle = "#fff";
  context.fillRect(0, 0, canvas.width, canvas.height);
  context.drawImage(image, 0, 0, canvas.width, canvas.height);
  image.close();
  const encode = (type: string, quality?: number) => new Promise<Blob | null>(done => canvas.toBlob(done, type, quality));
  const png = await encode("image/png");
  if (png && png.size <= 11 * 1024 * 1024) return png;
  const jpeg = await encode("image/jpeg", 0.92);
  if (!jpeg) throw Error("The image could not be converted");
  return jpeg;
}

/** Any audio the browser can play becomes the 16 kHz mono WAV that dictation uses. */
async function audioBlob(file: Blob): Promise<Blob> {
  const context = new AudioContext({ sampleRate: RATE });
  let audio: AudioBuffer;
  try { audio = await context.decodeAudioData(await file.arrayBuffer()); }
  finally { void context.close(); }
  const pcm = new Int16Array(audio.length);
  const channels = Array.from({ length: audio.numberOfChannels }, (_, index) => audio.getChannelData(index));
  for (let index = 0; index < pcm.length; index++) {
    let sum = 0;
    for (const channel of channels) sum += channel[index];
    pcm[index] = Math.max(-1, Math.min(1, sum / channels.length)) * 32767;
  }
  const head = new DataView(new ArrayBuffer(44));
  const word = (at: number, value: string) => [...value].forEach((letter, index) => head.setUint8(at + index, letter.charCodeAt(0)));
  word(0, "RIFF"); head.setUint32(4, 36 + pcm.byteLength, true); word(8, "WAVEfmt ");
  head.setUint32(16, 16, true); head.setUint16(20, 1, true); head.setUint16(22, 1, true);
  head.setUint32(24, RATE, true); head.setUint32(28, RATE * 2, true);
  head.setUint16(32, 2, true); head.setUint16(34, 16, true);
  word(36, "data"); head.setUint32(40, pcm.byteLength, true);
  return new Blob([head, pcm], { type: "audio/wav" });
}

export async function readFile(file: File): Promise<Opened> {
  const name = file.name.replace(/\.[^.]+$/, "");
  if (file.type.startsWith("image/"))
    return { name, extracted: "image", text: (await upload<{ text: string }>("/api/reader-ocr", await imageBlob(file))).text };
  if (file.type.startsWith("audio/") || file.type.startsWith("video/"))
    return { name, extracted: "audio", text: (await upload<{ text: string }>("/api/reader-transcribe", await audioBlob(file))).text };
  if (file.size > MAX_TEXT_BYTES) throw Error("Text files can be up to 4 MB");
  const text = await file.text();
  if (text.includes("\0")) throw Error("This file is not text, an image or audio");
  return { name, text };
}

export const localHost: ReaderHost = {
  save: async (name, text) => (await api<{ path: string }>("/api/reader-save-text", { name, text })).path,
  saveAudio: async (name, text) => (await api<{ path: string }>("/api/reader-save-audio", { name, text })).path,
};
