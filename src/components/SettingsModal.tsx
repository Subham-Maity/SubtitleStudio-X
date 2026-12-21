import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { AnimatePresence, motion } from "motion/react";
import {
  CheckCircle2,
  Cpu,
  Download,
  FolderOpen,
  KeyRound,
  Layers,
  Loader2,
  RefreshCw,
  ShieldCheck,
  Subtitles,
  Trash2,
  X,
} from "lucide-react";
import { toast } from "sonner";
import {
  deleteApiKey,
  deleteWhisperModel,
  detectLocalLlms,
  downloadWhisperModel,
  formatTauriError,
  getAiSettings,
  listProviders,
  listWhisperModels,
  revealInExplorer,
  saveAiSettings,
  saveApiKey,
  testApiKey,
} from "@/lib/tauri";
import {
  LANGUAGE_OPTIONS,
  type AiSettings,
  type ModelDownloadProgress,
  type ProviderTestResult,
  type SettingsTab,
} from "@/types/studio";
import { useAppStore } from "@/stores/appStore";
import { Button } from "@/components/ui/button";
import { Badge, Card } from "@/components/ui/card";
import { ProviderComparePopover } from "@/components/ProviderComparePopover";

interface SettingsModalProps {
  open: boolean;
  onClose: () => void;
}

const DEFAULT_AI_SETTINGS: AiSettings = {
  subtitlesAsrProvider: "local_whisper",
  subtitlesAsrModel: "large-v3-turbo-q5_0",
  subtitlesLanguage: "hi",
  preferGpu: true,
  batchAsrProvider: "local_whisper",
  batchAsrModel: "large-v3-turbo-q5_0",
  batchTextProvider: "local_translit",
  batchTextModel: "rule-based",
  batchFallbackTextProvider: null,
  batchFallbackTextModel: null,
  batchConcurrency: 3,
  useTranslationCache: true,
  neverSendAudioToCloud: true,
  customOpenaiBaseUrl: null,
  customBaseUrlApproved: false,
  defaultOutputSubfolder: "SubtitleStudio Output",
  recentFolders: [],
};

export function SettingsModal({ open, onClose }: SettingsModalProps) {
  const queryClient = useQueryClient();
  const { settingsTab, setSettingsTab } = useAppStore();
  const [draft, setDraft] = useState<AiSettings>(DEFAULT_AI_SETTINGS);
  const [saving, setSaving] = useState(false);

  // Model library state
  const [downloadingId, setDownloadingId] = useState<string | null>(null);
  const [dlProgress, setDlProgress] = useState<ModelDownloadProgress | null>(null);

  // API key form state (never persisted in frontend storage)
  const [keyInputs, setKeyInputs] = useState<Record<string, string>>({});
  const [testResults, setTestResults] = useState<Record<string, ProviderTestResult>>({});
  const [testingId, setTestingId] = useState<string | null>(null);

  const { data: settings } = useQuery({
    queryKey: ["ai-settings"],
    queryFn: getAiSettings,
    enabled: open,
  });

  const { data: models = [], isLoading: modelsLoading } = useQuery({
    queryKey: ["whisper-models"],
    queryFn: listWhisperModels,
    enabled: open,
  });

  const { data: providers = [], refetch: refetchProviders } = useQuery({
    queryKey: ["providers"],
    queryFn: listProviders,
    enabled: open,
  });

  const { data: localLlms = [], refetch: refetchLocalLlms, isFetching: scanningLlms } = useQuery({
    queryKey: ["local-llms"],
    queryFn: detectLocalLlms,
    enabled: open && (settingsTab === "batch" || settingsTab === "models"),
  });

  useEffect(() => {
    if (settings) {
      setDraft(settings);
    }
  }, [settings]);

  useEffect(() => {
    if (!open) return;
    const unlisten = listen<ModelDownloadProgress>("model://progress", (ev) => {
      setDlProgress(ev.payload);
      if (ev.payload.done) {
        setDownloadingId(null);
        void queryClient.invalidateQueries({ queryKey: ["whisper-models"] });
      }
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [open, queryClient]);

  const handleSaveSettings = async () => {
    setSaving(true);
    try {
      const saved = await saveAiSettings(draft);
      setDraft(saved);
      await queryClient.invalidateQueries({ queryKey: ["ai-settings"] });
      toast.success("AI settings saved");
    } catch (err) {
      toast.error(formatTauriError(err));
    } finally {
      setSaving(false);
    }
  };

  const handleDownloadModel = async (modelId: string) => {
    setDownloadingId(modelId);
    setDlProgress({ modelId, downloadedBytes: 0, totalBytes: null, pct: 0, done: false });
    try {
      await downloadWhisperModel(modelId);
      await queryClient.invalidateQueries({ queryKey: ["whisper-models"] });
      toast.success(`Downloaded ${modelId}`);
    } catch (err) {
      toast.error(formatTauriError(err, "Model download failed"));
    } finally {
      setDownloadingId(null);
    }
  };

  const handleDeleteModel = async (modelId: string) => {
    try {
      await deleteWhisperModel(modelId);
      await queryClient.invalidateQueries({ queryKey: ["whisper-models"] });
      toast.success(`Removed ${modelId}`);
    } catch (err) {
      toast.error(formatTauriError(err));
    }
  };

  const handleSaveKey = async (providerId: string) => {
    const val = (keyInputs[providerId] ?? "").trim();
    if (!val) {
      toast.error("Enter an API key first");
      return;
    }
    try {
      await saveApiKey(providerId, val);
      setKeyInputs((prev) => ({ ...prev, [providerId]: "" }));
      await refetchProviders();
      toast.success(`Saved ${providerId} key to OS credential store`);
    } catch (err) {
      toast.error(formatTauriError(err));
    }
  };

  const handleDeleteKey = async (providerId: string) => {
    try {
      await deleteApiKey(providerId);
      setTestResults((prev) => {
        const next = { ...prev };
        delete next[providerId];
        return next;
      });
      await refetchProviders();
      toast.success(`Removed ${providerId} key`);
    } catch (err) {
      toast.error(formatTauriError(err));
    }
  };

  const handleTestKey = async (providerId: string) => {
    setTestingId(providerId);
    try {
      const res = await testApiKey(providerId);
      setTestResults((prev) => ({ ...prev, [providerId]: res }));
      if (res.ok) toast.success(`${providerId} connected (${res.latencyMs} ms)`);
      else toast.error(res.message);
    } catch (err) {
      toast.error(formatTauriError(err));
    } finally {
      setTestingId(null);
    }
  };

  const tabs: Array<{ id: SettingsTab; label: string; icon: typeof Subtitles }> = [
    { id: "subtitles", label: "Subtitles", icon: Subtitles },
    { id: "batch", label: "Extract & Translate", icon: Layers },
    { id: "models", label: "Model Library", icon: Cpu },
    { id: "keys", label: "API Keys", icon: KeyRound },
  ];

  const whisperModels = models.filter((m) => m.kind === "whisper");
  const asrProviders = providers.filter((p) => p.supportsAsr);
  const textProviders = providers.filter((p) => p.supportsText);
  const keyProviders = providers.filter((p) => p.requiresKey);

  return (
    <AnimatePresence>
      {open && (
        <motion.div
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.15 }}
          className="fixed inset-0 z-50 bg-black/75 backdrop-blur-md flex items-center justify-center p-4"
          onClick={onClose}
        >
          <motion.div
            initial={{ opacity: 0, scale: 0.96, y: 8 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.97, y: 6 }}
            transition={{ duration: 0.18 }}
            className="w-full max-w-3xl max-h-[88vh] flex flex-col"
            onClick={(e) => e.stopPropagation()}
          >
            <Card className="w-full flex flex-col max-h-[88vh] bg-zinc-950/95 border-zinc-800 overflow-hidden">
              <div className="px-6 py-4 border-b border-zinc-800 flex items-center justify-between gap-3 shrink-0">
                <div className="flex items-center gap-3">
                  <div className="p-2 rounded-xl bg-indigo-500/15 border border-indigo-500/30 text-indigo-400">
                    <Cpu className="w-5 h-5" />
                  </div>
                  <div>
                    <div className="flex items-center gap-2">
                      <h3 className="text-base font-bold text-white">Settings &rarr; AI</h3>
                      <ProviderComparePopover />
                    </div>
                    <p className="text-[11px] text-zinc-400">
                      Configure models separately for Subtitles and Extract &amp; Translate
                    </p>
                  </div>
                </div>
                <button
                  type="button"
                  onClick={onClose}
                  aria-label="Close settings"
                  className="p-1.5 rounded-lg text-zinc-400 hover:text-white hover:bg-zinc-800 cursor-pointer"
                >
                  <X className="w-4 h-4" />
                </button>
              </div>

              <div className="px-6 pt-3 pb-0 border-b border-zinc-800 flex gap-1.5 overflow-x-auto shrink-0">
                {tabs.map((t) => {
                  const Icon = t.icon;
                  const active = settingsTab === t.id;
                  return (
                    <button
                      key={t.id}
                      type="button"
                      onClick={() => setSettingsTab(t.id)}
                      className={`inline-flex items-center gap-1.5 px-3 py-2 text-xs font-semibold border-b-2 transition-colors cursor-pointer whitespace-nowrap ${
                        active
                          ? "border-indigo-500 text-white"
                          : "border-transparent text-zinc-400 hover:text-zinc-200"
                      }`}
                    >
                      <Icon className="w-3.5 h-3.5" />
                      {t.label}
                    </button>
                  );
                })}
              </div>

              <div className="flex-1 overflow-y-auto p-6 space-y-5">
                {settingsTab === "subtitles" && (
                  <div className="space-y-4">
                    <p className="text-xs text-zinc-400">
                      Used by the single-video <strong className="text-zinc-200">Projects / Editor</strong> workflow.
                    </p>

                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                      <label className="space-y-1.5 text-xs">
                        <span className="text-zinc-300 font-medium">Speech model (Whisper)</span>
                        <span className="block text-[10.5px] leading-snug text-zinc-500">The model that listens to audio in the Projects editor. Bigger = more accurate but slower. large-v3-turbo-q5_0 is the best balance for most GPUs.</span>
                        <select
                          value={draft.subtitlesAsrModel}
                          onChange={(e) => setDraft({ ...draft, subtitlesAsrModel: e.target.value })}
                          className="w-full rounded-xl bg-zinc-900 border border-zinc-700 px-3 py-2 text-xs text-white"
                        >
                          {whisperModels.map((m) => (
                            <option key={m.id} value={m.id}>
                              {m.id} {m.downloaded ? "(Ready)" : "(Not downloaded)"}
                            </option>
                          ))}
                        </select>
                      </label>

                      <label className="space-y-1.5 text-xs">
                        <span className="text-zinc-300 font-medium">Default language</span>
                        <span className="block text-[10.5px] leading-snug text-zinc-500">The language new projects start with. Auto-detect works for most videos.</span>
                        <select
                          value={draft.subtitlesLanguage}
                          onChange={(e) => setDraft({ ...draft, subtitlesLanguage: e.target.value })}
                          className="w-full rounded-xl bg-zinc-900 border border-zinc-700 px-3 py-2 text-xs text-white"
                        >
                          {LANGUAGE_OPTIONS.map((o) => (
                            <option key={o.code} value={o.code}>
                              {o.name}
                            </option>
                          ))}
                        </select>
                      </label>
                    </div>

                    <label className="flex items-center gap-2 text-xs text-zinc-300 cursor-pointer">
                      <input
                        type="checkbox"
                        checked={draft.preferGpu}
                        onChange={(e) => setDraft({ ...draft, preferGpu: e.target.checked })}
                      />
                      Prefer GPU acceleration (Vulkan / Metal) with automatic CPU fallback
                    </label>
                  </div>
                )}

                {settingsTab === "batch" && (
                  <div className="space-y-4">
                    <div className="rounded-xl border border-indigo-500/30 bg-indigo-950/20 p-3 text-xs text-zinc-300 space-y-1.5">
                      <p>
                        Used by <strong className="text-white">Extract &amp; Translate</strong>. It works in two steps:
                      </p>
                      <ol className="list-decimal list-inside space-y-0.5 text-zinc-400">
                        <li>
                          <b className="text-zinc-200">Speech &rarr; text</b> listens to the video on your PC and writes
                          down what is said.
                        </li>
                        <li>
                          <b className="text-zinc-200">Text &rarr; text</b> turns that writing into English or Hinglish.
                          Only text is sent, never audio.
                        </li>
                      </ol>
                      <p className="text-emerald-300/90">
                        Recommended: Local Whisper + large-v3-turbo-q5_0, then Google Gemini + gemini-2.5-flash-lite,
                        fallback DeepSeek.
                      </p>
                    </div>

                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                      <label className="space-y-1.5 text-xs">
                        <span className="text-zinc-300 font-medium">Step 1 &middot; Speech &rarr; text</span>
                        <span className="block text-[10.5px] leading-snug text-zinc-500">Who listens to the audio. Local Whisper runs free on your PC; cloud options upload audio.</span>
                        <select
                          value={draft.batchAsrProvider}
                          onChange={(e) => {
                            const nextP = e.target.value;
                            const found = asrProviders.find((p) => p.id === nextP);
                            setDraft({
                              ...draft,
                              batchAsrProvider: nextP,
                              batchAsrModel: found?.defaultAsrModel ?? draft.batchAsrModel,
                            });
                          }}
                          className="w-full rounded-xl bg-zinc-900 border border-zinc-700 px-3 py-2 text-xs text-white"
                        >
                          {asrProviders.map((p) => (
                            <option key={p.id} value={p.id}>
                              {p.label} {p.requiresKey && !p.configured ? "(No key)" : ""}
                            </option>
                          ))}
                        </select>
                      </label>

                      <label className="space-y-1.5 text-xs">
                        <span className="text-zinc-300 font-medium">Speech model</span>
                        <span className="block text-[10.5px] leading-snug text-zinc-500">Must say (Ready). If it says (Not downloaded), get it in the Model Library tab.</span>
                        {draft.batchAsrProvider === "local_whisper" ? (
                          <select
                            value={draft.batchAsrModel}
                            onChange={(e) => setDraft({ ...draft, batchAsrModel: e.target.value })}
                            className="w-full rounded-xl bg-zinc-900 border border-zinc-700 px-3 py-2 text-xs text-white"
                          >
                            {whisperModels.map((m) => (
                              <option key={m.id} value={m.id}>
                                {m.id} {m.downloaded ? "(Ready)" : "(Not downloaded)"}
                              </option>
                            ))}
                          </select>
                        ) : (
                          <input
                            type="text"
                            value={draft.batchAsrModel}
                            onChange={(e) => setDraft({ ...draft, batchAsrModel: e.target.value })}
                            className="w-full rounded-xl bg-zinc-900 border border-zinc-700 px-3 py-2 text-xs text-white font-mono"
                          />
                        )}
                      </label>

                      <label className="space-y-1.5 text-xs">
                        <span className="text-zinc-300 font-medium">Step 2 &middot; Translator</span>
                        <span className="block text-[10.5px] leading-snug text-zinc-500">Who turns the text into English. Needs a saved API key (API Keys tab). &ldquo;Rule-based&rdquo; is offline but can only write Hinglish letters, not English.</span>
                        <select
                          value={draft.batchTextProvider}
                          onChange={(e) => {
                            const nextP = e.target.value;
                            const found = textProviders.find((p) => p.id === nextP);
                            setDraft({
                              ...draft,
                              batchTextProvider: nextP,
                              batchTextModel: found?.defaultTextModel ?? "default",
                            });
                          }}
                          className="w-full rounded-xl bg-zinc-900 border border-zinc-700 px-3 py-2 text-xs text-white"
                        >
                          {textProviders.map((p) => (
                            <option key={p.id} value={p.id}>
                              {p.label} {p.requiresKey && !p.configured ? "(No key)" : ""}
                            </option>
                          ))}
                        </select>
                      </label>

                      <label className="space-y-1.5 text-xs">
                        <span className="text-zinc-300 font-medium">Translator model</span>
                        <span className="block text-[10.5px] leading-snug text-zinc-500">Exact model name at that provider. For Gemini use gemini-2.5-flash-lite (cheap and fast).</span>
                        <input
                          type="text"
                          value={draft.batchTextModel}
                          onChange={(e) => setDraft({ ...draft, batchTextModel: e.target.value })}
                          className="w-full rounded-xl bg-zinc-900 border border-zinc-700 px-3 py-2 text-xs text-white font-mono"
                        />
                      </label>

                      <label className="space-y-1.5 text-xs">
                        <span className="text-zinc-300 font-medium">Backup translator (optional)</span>
                        <span className="block text-[10.5px] leading-snug text-zinc-500">Used only if the main translator fails or hits its limit. Pick a second provider with a saved key, e.g. DeepSeek.</span>
                        <select
                          value={draft.batchFallbackTextProvider ?? ""}
                          onChange={(e) => {
                            const val = e.target.value || null;
                            const found = val ? textProviders.find((p) => p.id === val) : null;
                            setDraft({
                              ...draft,
                              batchFallbackTextProvider: val,
                              batchFallbackTextModel: found?.defaultTextModel ?? null,
                            });
                          }}
                          className="w-full rounded-xl bg-zinc-900 border border-zinc-700 px-3 py-2 text-xs text-white"
                        >
                          <option value="">None (use local fallback)</option>
                          {textProviders
                            .filter((p) => p.id !== "local_translit")
                            .map((p) => (
                              <option key={p.id} value={p.id}>
                                {p.label}
                              </option>
                            ))}
                        </select>
                      </label>

                      <label className="space-y-1.5 text-xs">
                        <span className="text-zinc-300 font-medium">Requests at the same time (1&ndash;6)</span>
                        <span className="block text-[10.5px] leading-snug text-zinc-500">How many translation requests are sent together. Higher is faster; lower it to 1&ndash;2 if you see &ldquo;rate limit&rdquo; errors on a free key. 3 is a good default.</span>
                        <input
                          type="number"
                          min={1}
                          max={6}
                          value={draft.batchConcurrency}
                          onChange={(e) =>
                            setDraft({
                              ...draft,
                              batchConcurrency: Math.min(6, Math.max(1, Number(e.target.value) || 1)),
                            })
                          }
                          className="w-full rounded-xl bg-zinc-900 border border-zinc-700 px-3 py-2 text-xs text-white"
                        />
                      </label>
                    </div>

                    <div className="space-y-2 pt-2 border-t border-zinc-800/80">
                      <label className="flex items-center gap-2 text-xs text-zinc-300 cursor-pointer">
                        <input
                          type="checkbox"
                          checked={draft.useTranslationCache}
                          onChange={(e) =>
                            setDraft({ ...draft, useTranslationCache: e.target.checked })
                          }
                        />
                        Remember translations (re-running the same video costs $0)
                      </label>
                      <label className="flex items-center gap-2 text-xs text-zinc-200 cursor-pointer">
                        <input
                          type="checkbox"
                          checked={draft.neverSendAudioToCloud}
                          onChange={(e) =>
                            setDraft({ ...draft, neverSendAudioToCloud: e.target.checked })
                          }
                        />
                        <ShieldCheck className="w-3.5 h-3.5 text-emerald-400" />
                        Never upload audio (only text is ever sent to the translator)
                      </label>
                    </div>

                    {draft.batchTextProvider === "custom_openai" && (
                      <div className="p-3 rounded-xl border border-amber-500/30 bg-amber-950/20 space-y-2">
                        <label className="space-y-1 text-xs block">
                          <span className="text-amber-300 font-semibold">Custom OpenAI-Compatible Base URL</span>
                          <input
                            type="text"
                            placeholder="https://your-host/v1"
                            value={draft.customOpenaiBaseUrl ?? ""}
                            onChange={(e) =>
                              setDraft({ ...draft, customOpenaiBaseUrl: e.target.value })
                            }
                            className="w-full rounded-lg bg-zinc-950 border border-zinc-700 px-3 py-1.5 text-xs text-white font-mono"
                          />
                        </label>
                        <label className="flex items-center gap-2 text-[11px] text-zinc-300 cursor-pointer">
                          <input
                            type="checkbox"
                            checked={draft.customBaseUrlApproved}
                            onChange={(e) =>
                              setDraft({ ...draft, customBaseUrlApproved: e.target.checked })
                            }
                          />
                          I trust this endpoint to receive transcript text (plain http:// allowed on localhost only)
                        </label>
                      </div>
                    )}
                  </div>
                )}

                {settingsTab === "models" && (
                  <div className="space-y-4">
                    {modelsLoading ? (
                      <div className="py-8 flex items-center justify-center gap-2 text-xs text-zinc-400">
                        <Loader2 className="w-4 h-4 animate-spin text-indigo-400" />
                        Checking local models...
                      </div>
                    ) : (
                      <div className="space-y-2.5">
                        {models.map((m) => {
                          const usedBySub = draft.subtitlesAsrModel === m.id;
                          const usedByBatch = draft.batchAsrModel === m.id;
                          const isDl = downloadingId === m.id;
                          const pct = isDl && dlProgress?.modelId === m.id ? dlProgress.pct : 0;
                          return (
                            <div
                              key={m.id}
                              className="p-3.5 rounded-xl bg-zinc-900/70 border border-zinc-800 space-y-2"
                            >
                              <div className="flex items-center justify-between gap-3 flex-wrap">
                                <div className="min-w-0">
                                  <div className="flex items-center gap-1.5 flex-wrap">
                                    <span className="text-xs font-bold text-white">{m.label}</span>
                                    <Badge variant="default">{m.approxSizeMb} MB</Badge>
                                    <Badge variant="warning">{m.vramNote}</Badge>
                                    {m.kind === "vad" && <Badge variant="success">VAD</Badge>}
                                    {usedBySub && <Badge variant="default">Subtitles</Badge>}
                                    {usedByBatch && <Badge variant="default">Batch</Badge>}
                                  </div>
                                  <p className="text-[11px] font-mono text-zinc-500 mt-0.5 truncate">
                                    {m.fileName}
                                  </p>
                                </div>

                                <div className="flex items-center gap-1.5 shrink-0">
                                  {m.downloaded ? (
                                    <>
                                      <Badge variant="success">
                                        <CheckCircle2 className="w-3 h-3" /> Ready
                                      </Badge>
                                      <Button
                                        size="sm"
                                        variant="ghost"
                                        onClick={() => void revealInExplorer(m.localPath)}
                                        title="Reveal in Explorer"
                                      >
                                        <FolderOpen className="w-3.5 h-3.5" />
                                      </Button>
                                      <Button
                                        size="sm"
                                        variant="ghost"
                                        onClick={() => void handleDeleteModel(m.id)}
                                        title="Delete model"
                                      >
                                        <Trash2 className="w-3.5 h-3.5 text-red-400" />
                                      </Button>
                                    </>
                                  ) : (
                                    <Button
                                      size="sm"
                                      disabled={downloadingId !== null}
                                      onClick={() => void handleDownloadModel(m.id)}
                                    >
                                      {isDl ? (
                                        <>
                                          <Loader2 className="w-3.5 h-3.5 animate-spin" />
                                          {pct}%
                                        </>
                                      ) : (
                                        <>
                                          <Download className="w-3.5 h-3.5" />
                                          Download
                                        </>
                                      )}
                                    </Button>
                                  )}
                                </div>
                              </div>

                              {isDl && (
                                <div className="w-full h-1.5 bg-zinc-800 rounded-full overflow-hidden">
                                  <div
                                    className="h-full bg-indigo-500 transition-all duration-200"
                                    style={{ width: `${Math.max(4, pct)}%` }}
                                  />
                                </div>
                              )}
                            </div>
                          );
                        })}
                      </div>
                    )}

                    <div className="pt-3 border-t border-zinc-800 space-y-2">
                      <div className="flex items-center justify-between">
                        <h4 className="text-xs font-semibold text-zinc-200">
                          Detected Local LLM Servers (Ollama / LM Studio)
                        </h4>
                        <Button
                          size="sm"
                          variant="ghost"
                          disabled={scanningLlms}
                          onClick={() => void refetchLocalLlms()}
                        >
                          <RefreshCw className={`w-3 h-3 ${scanningLlms ? "animate-spin" : ""}`} />
                          Refresh
                        </Button>
                      </div>
                      <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
                        {localLlms.map((srv) => (
                          <div
                            key={srv.provider}
                            className="p-3 rounded-xl border border-zinc-800 bg-zinc-900/50 text-xs space-y-1"
                          >
                            <div className="flex items-center justify-between">
                              <span className="font-semibold text-white uppercase">
                                {srv.provider.replace("_", " ")}
                              </span>
                              <Badge variant={srv.running ? "success" : "warning"}>
                                {srv.running ? "Running" : "Offline"}
                              </Badge>
                            </div>
                            <div className="font-mono text-[10px] text-zinc-500">{srv.baseUrl}</div>
                            {srv.models.length > 0 && (
                              <div className="text-[11px] text-zinc-300 truncate">
                                Models: {srv.models.join(", ")}
                              </div>
                            )}
                          </div>
                        ))}
                      </div>
                    </div>
                  </div>
                )}

                {settingsTab === "keys" && (
                  <div className="space-y-4">
                    <div className="p-3 rounded-xl border border-emerald-500/30 bg-emerald-950/20 flex items-center gap-2 text-xs text-emerald-200">
                      <ShieldCheck className="w-4 h-4 shrink-0" />
                      Keys are stored exclusively in your OS credential store
                      {keyProviders[0] ? ` (${keyProviders[0].storeLabel})` : ""}. They never enter SQLite, logs, or exports.
                    </div>

                    <div className="space-y-3">
                      {keyProviders.map((p) => {
                        const res = testResults[p.id];
                        return (
                          <div
                            key={p.id}
                            className="p-3.5 rounded-xl bg-zinc-900/70 border border-zinc-800 space-y-2.5"
                          >
                            <div className="flex items-center justify-between gap-2 flex-wrap">
                              <div>
                                <div className="flex items-center gap-2">
                                  <span className="text-xs font-bold text-white">{p.label}</span>
                                  {p.configured ? (
                                    <Badge variant="success">
                                      Saved (••••{p.last4 ?? "****"})
                                    </Badge>
                                  ) : (
                                    <Badge variant="warning">Not configured</Badge>
                                  )}
                                </div>
                                <p className="text-[11px] text-zinc-500 mt-0.5">{p.notes}</p>
                              </div>

                              <div className="flex items-center gap-1.5">
                                <Button
                                  size="sm"
                                  variant="secondary"
                                  disabled={!p.configured || testingId === p.id}
                                  onClick={() => void handleTestKey(p.id)}
                                >
                                  {testingId === p.id ? (
                                    <Loader2 className="w-3 h-3 animate-spin" />
                                  ) : (
                                    "Test"
                                  )}
                                </Button>
                                {p.configured && (
                                  <Button
                                    size="sm"
                                    variant="destructive"
                                    onClick={() => void handleDeleteKey(p.id)}
                                  >
                                    Remove
                                  </Button>
                                )}
                              </div>
                            </div>

                            <div className="flex gap-2">
                              <input
                                type="password"
                                autoComplete="off"
                                placeholder={`Enter ${p.label} API key...`}
                                value={keyInputs[p.id] ?? ""}
                                onChange={(e) =>
                                  setKeyInputs((prev) => ({ ...prev, [p.id]: e.target.value }))
                                }
                                className="flex-1 rounded-lg bg-zinc-950 border border-zinc-700 px-3 py-1.5 text-xs text-white font-mono"
                              />
                              <Button
                                size="sm"
                                onClick={() => void handleSaveKey(p.id)}
                                disabled={!(keyInputs[p.id] ?? "").trim()}
                              >
                                Save
                              </Button>
                            </div>

                            {res && (
                              <div
                                className={`text-[11px] rounded-lg px-2.5 py-1.5 border ${
                                  res.ok
                                    ? "bg-emerald-950/30 border-emerald-500/30 text-emerald-300"
                                    : "bg-red-950/30 border-red-500/30 text-red-300"
                                }`}
                              >
                                {res.message} {res.ok ? `(${res.latencyMs} ms)` : ""}
                              </div>
                            )}
                          </div>
                        );
                      })}
                    </div>
                  </div>
                )}
              </div>

              <div className="px-6 py-3.5 border-t border-zinc-800 flex items-center justify-between shrink-0 bg-zinc-950">
                <Button variant="ghost" size="sm" onClick={onClose}>
                  Close
                </Button>
                {(settingsTab === "subtitles" || settingsTab === "batch") && (
                  <Button size="sm" disabled={saving} onClick={() => void handleSaveSettings()}>
                    {saving && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
                    Save Settings
                  </Button>
                )}
              </div>
            </Card>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}

