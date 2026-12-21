import type { JobSettings } from "@/types/studio";

export type TemplateId =
  | "english_text"
  | "english_srt"
  | "hinglish_srt"
  | "everything"
  | "offline"
  | "custom";

export interface JobTemplate {
  id: TemplateId;
  title: string;
  /** One line: what the user gets. */
  summary: string;
  /** Bullet points shown when the card is selected. */
  details: string[];
  /** True when the template produces English and therefore needs a translator. */
  needsTranslator: boolean;
  apply: (prev: JobSettings) => JobSettings;
}

export const JOB_TEMPLATES: JobTemplate[] = [
  {
    id: "english_text",
    title: "English text files",
    summary: "One plain English .txt per video. Best for reading, notes or AI prompts.",
    details: [
      "Output: <video name>.en.txt — clean paragraphs, no timestamps",
      "Hindi / Hinglish speech is translated to simple English",
      "Needs a translator (Gemini, DeepSeek, etc.) — about $0.01 per hour of video",
    ],
    needsTranslator: true,
    apply: (prev) => ({
      ...prev,
      preset: "balanced",
      outputTracks: ["en_simple"],
      translationStyle: "simple",
      formats: ["txt_clean"],
      combineMode: "separate",
      timestampStyle: "none",
    }),
  },
  {
    id: "english_srt",
    title: "English subtitles",
    summary: "One English .srt per video, timed to the speech. For YouTube or any video player.",
    details: [
      "Output: <video name>.en.srt",
      "Subtitle lines are split at sentence ends, max 2 lines of 42 characters",
      "Needs a translator (Gemini, DeepSeek, etc.)",
    ],
    needsTranslator: true,
    apply: (prev) => ({
      ...prev,
      preset: "balanced",
      outputTracks: ["en_simple"],
      translationStyle: "natural",
      formats: ["srt"],
      combineMode: "separate",
      timestampStyle: "full_ms",
    }),
  },
  {
    id: "hinglish_srt",
    title: "Hinglish subtitles",
    summary: "Hindi speech written in English letters (\u201cAap kaise ho\u201d) as .srt + .txt.",
    details: [
      "Output: <video name>.hi-roman.srt and .txt",
      "Words stay Hindi, only the script changes to Roman letters",
      "Works offline; a translator gives more natural spelling",
    ],
    needsTranslator: false,
    apply: (prev) => ({
      ...prev,
      preset: "balanced",
      outputTracks: ["hinglish"],
      formats: ["srt", "txt_clean"],
      combineMode: "separate",
      timestampStyle: "full_ms",
    }),
  },
  {
    id: "everything",
    title: "Everything (folder pack)",
    summary: "Original + English + Hinglish, subtitles and text, plus one merged file for the whole folder.",
    details: [
      "Per video: .srt, timed .txt and clean .txt for each language",
      "Also one merged master file covering all videos",
      "Slowest and uses the most translator tokens",
    ],
    needsTranslator: true,
    apply: (prev) => ({
      ...prev,
      preset: "balanced",
      outputTracks: ["original", "en_simple", "hinglish"],
      formats: ["srt", "txt_timed", "txt_clean"],
      combineMode: "both",
      timestampStyle: "full_ms",
    }),
  },
  {
    id: "offline",
    title: "100% offline",
    summary: "No internet and no API key. Original Hindi text + Hinglish letters.",
    details: [
      "Nothing leaves your PC",
      "English is NOT possible offline unless you run a local LLM (Ollama / LM Studio)",
      "Output: original .srt/.txt and Hinglish .srt/.txt per video",
    ],
    needsTranslator: false,
    apply: (prev) => ({
      ...prev,
      preset: "all_offline",
      outputTracks: ["original", "hinglish"],
      formats: ["srt", "txt_clean"],
      combineMode: "separate",
      timestampStyle: "full_ms",
      neverSendAudioToCloud: true,
    }),
  },
  {
    id: "custom",
    title: "Custom",
    summary: "Choose every option yourself: languages, formats, timestamps, audio cleanup.",
    details: ["All settings open below, each with a short explanation"],
    needsTranslator: false,
    apply: (prev) => ({ ...prev }),
  },
];

/** True when the configured text provider can actually translate into English. */
export function canTranslateToEnglish(textProvider: string): boolean {
  return textProvider !== "local_translit" && textProvider.trim() !== "";
}
