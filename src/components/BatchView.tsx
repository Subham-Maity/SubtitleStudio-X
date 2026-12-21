import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { listen } from "@tauri-apps/api/event";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  Copy,
  Eye,
  FolderOpen,
  Layers,
  Loader2,
  Pause,
  Play,
  RefreshCw,
  RotateCcw,
  Settings2,
  Square,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { toast } from "sonner";
import {
  cancelJob,
  createJob,
  estimateJob,
  formatTauriError,
  getAiSettings,
  getJob,
  getJobItemSegments,
  importVideo,
  listJobs,
  listLanguages,
  listProviders,
  listWhisperModels,
  pauseJob,
  reexportJob,
  removeJobItem,
  resumeJob,
  retryJobItem,
  revealInExplorer,
  scanJobInputs,
  suggestAiSetup,
} from "@/lib/tauri";
import type {
  CombineMode,
  InputSortOrder,
  Job,
  JobInputSpec,
  JobItem,
  JobOutputFormat,
  JobSettings,
  JobUpdateEvent,
  OutputTrack,
  ScannedInput,
  TimestampStyle,
  TranslationStyle,
  VadSensitivity,
} from "@/types/studio";
import { useAppStore } from "@/stores/appStore";
import { Button } from "@/components/ui/button";
import { Badge, Card } from "@/components/ui/card";
import { ProviderComparePopover } from "@/components/ProviderComparePopover";
import { JobPreviewDrawer } from "@/components/JobPreviewDrawer";
import {
  JOB_TEMPLATES,
  canTranslateToEnglish,
  type JobTemplate,
  type TemplateId,
} from "@/components/batch/jobTemplates";

const selectCls =
  "w-full rounded-lg bg-zinc-900 border border-zinc-700 px-2 py-1.5 text-[11px] text-white";
const inputCls =
  "w-full rounded-lg bg-zinc-900 border border-zinc-700 px-2.5 py-1.5 text-[11px] text-white";

function Hint({ children }: { children: ReactNode }) {
  return <p className="text-[10px] leading-snug text-zinc-500">{children}</p>;
}

function StepTitle({ n, title }: { n: number; title: string }) {
  return (
    <div className="flex items-center gap-2">
      <span className="flex h-5 w-5 items-center justify-center rounded-full bg-indigo-500/20 text-[10px] font-bold text-indigo-300">
        {n}
      </span>
      <span className="text-[12px] font-semibold text-white">{title}</span>
    </div>
  );
}

function StatusPill({
  ok,
  okText,
  badText,
  warn = false,
}: {
  ok: boolean;
  okText: string;
  badText: string;
  warn?: boolean;
}) {
  const cls = !ok
    ? "border-red-500/40 bg-red-950/40 text-red-300"
    : warn
      ? "border-amber-500/40 bg-amber-950/30 text-amber-300"
      : "border-emerald-500/40 bg-emerald-950/30 text-emerald-300";
  return (
    <span className={`rounded-full border px-2 py-0.5 text-[9.5px] font-semibold ${cls}`}>
      {ok ? okText : badText}
    </span>
  );
}

function formatDuration(ms: number): string {
  if (!ms || ms <= 0) return "--:--";
  const sec = Math.floor(ms / 1000);
  const h = Math.floor(sec / 3600);
  const m = Math.floor((sec % 3600) / 60);
  const s = sec % 60;
  return h > 0
    ? `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`
    : `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

function formatSize(bytes: number): string {
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function defaultJobSettings(): JobSettings {
  return {
    preset: "balanced",
    sourceRoot: null,
    outputDir: "",
    includeSubfolders: false,
    skipAlreadyDone: true,
    forceReprocess: false,
    retryFailedOnly: false,
    sortOrder: "name",
    skipFirstSec: 0,
    sourceLanguage: "auto",
    expectedLanguage: "hi",
    outputTracks: ["original", "en_simple", "hinglish"],
    translationStyle: "simple",
    keepEnglishWords: true,
    glossary: "",
    musicFilter: true,
    vadSensitivity: "medium",
    heavyMusicIsolation: false,
    asrProvider: "local_whisper",
    asrModel: "large-v3-turbo-q5_0",
    textProvider: "local_translit",
    textModel: "rule-based",
    fallbackTextProvider: null,
    fallbackTextModel: null,
    maxParallelTranslations: 3,
    useTranslationCache: true,
    neverSendAudioToCloud: true,
    formats: ["srt", "txt_timed", "txt_clean"],
    combineMode: "both",
    timestampStyle: "full_ms",
    namingTemplate: "{name}.{lang}.{ext}",
    segmenter: {
      maxCharsPerLine: 42,
      maxLines: 2,
      maxDurationMs: 7000,
      minGapMs: 20,
      pauseBreakMs: 650,
      tailPaddingMs: 120,
    },
    alsoCreateProjects: false,
  };
}

export function BatchView() {
  const queryClient = useQueryClient();
  const { openSettings, activeJobId, setActiveJobId, setActiveJobProgress } = useAppStore();

  const [panelOpen, setPanelOpen] = useState(true);
  const [templateId, setTemplateId] = useState<TemplateId>("english_text");
  const [settings, setSettings] = useState<JobSettings>(() =>
    JOB_TEMPLATES[0].apply(defaultJobSettings()),
  );
  const rehydrated = useRef(false);
  const [scanned, setScanned] = useState<ScannedInput[]>([]);
  const [rangeStart, setRangeStart] = useState(1);
  const [rangeEnd, setRangeEnd] = useState(999);
  const [activeJob, setActiveJob] = useState<Job | null>(null);
  const [previewItem, setPreviewItem] = useState<JobItem | null>(null);
  const [expandedErrorId, setExpandedErrorId] = useState<string | null>(null);
  const [reexportOpen, setReexportOpen] = useState(false);
  const [reexportFormats, setReexportFormats] = useState<JobOutputFormat[]>(["srt", "txt_clean"]);
  const [reexportCombine, setReexportCombine] = useState<CombineMode>("both");
  const [isStarting, setIsStarting] = useState(false);
  const [isDragOver, setIsDragOver] = useState(false);

  const { data: aiSettings } = useQuery({
    queryKey: ["ai-settings"],
    queryFn: getAiSettings,
  });

  const { data: languages = [] } = useQuery({
    queryKey: ["languages"],
    queryFn: listLanguages,
  });

  const { data: suggestion } = useQuery({
    queryKey: ["ai-suggestion"],
    queryFn: suggestAiSetup,
  });

  const { data: savedJobs = [] } = useQuery({
    queryKey: ["jobs"],
    queryFn: listJobs,
  });

  const { data: whisperModels = [] } = useQuery({
    queryKey: ["whisper-models"],
    queryFn: listWhisperModels,
  });

  const { data: providers = [] } = useQuery({
    queryKey: ["providers"],
    queryFn: listProviders,
  });

  // Sync persisted AI defaults into job settings once loaded.
  useEffect(() => {
    if (!aiSettings) return;
    setSettings((prev) => ({
      ...prev,
      asrProvider: aiSettings.batchAsrProvider,
      asrModel: aiSettings.batchAsrModel,
      textProvider: aiSettings.batchTextProvider,
      textModel: aiSettings.batchTextModel,
      fallbackTextProvider: aiSettings.batchFallbackTextProvider,
      fallbackTextModel: aiSettings.batchFallbackTextModel,
      maxParallelTranslations: aiSettings.batchConcurrency,
      useTranslationCache: aiSettings.useTranslationCache,
      neverSendAudioToCloud: aiSettings.neverSendAudioToCloud,
    }));
  }, [aiSettings]);

  // Rehydrate active or most recent job on mount (survives tab switches and restarts).
  useEffect(() => {
    if (rehydrated.current || activeJob || savedJobs.length === 0) return;
    rehydrated.current = true;
    const preferred =
      (activeJobId ? savedJobs.find((j) => j.id === activeJobId) : undefined) ??
      savedJobs.find((j) => j.status === "running" || j.status === "paused" || j.status === "queued") ??
      savedJobs[0];
    if (preferred) {
      setActiveJob(preferred);
      setActiveJobId(preferred.id);
    }
  }, [savedJobs, activeJob, activeJobId, setActiveJobId]);

  // Subscribe to throttled job://update events.
  useEffect(() => {
    const unlisten = listen<JobUpdateEvent>("job://update", (ev) => {
      const p = ev.payload;
      setActiveJobProgress(p);
      setActiveJob((prev) => {
        if (!prev || prev.id !== p.jobId) return prev;
        const nextItems = p.item
          ? prev.items.map((it) => (it.id === p.item?.id ? p.item : it))
          : prev.items;
        return {
          ...prev,
          status: p.status,
          doneCount: p.totalItems > 0 ? p.doneCount : prev.doneCount,
          skippedCount: p.totalItems > 0 ? p.skippedCount : prev.skippedCount,
          failedCount: p.totalItems > 0 ? p.failedCount : prev.failedCount,
          overallPct: p.totalItems > 0 ? p.overallPct : prev.overallPct,
          elapsedMs: p.elapsedMs,
          etaMs: p.etaMs,
          mergedOutputs: p.mergedOutputs.length > 0 ? p.mergedOutputs : prev.mergedOutputs,
          items: nextItems,
        };
      });
      if (p.finished) {
        void getJob(p.jobId).then((fresh) => setActiveJob(fresh)).catch(() => undefined);
        void queryClient.invalidateQueries({ queryKey: ["jobs"] });
      }
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [queryClient, setActiveJobProgress]);

  const rangedInputs = useMemo(() => {
    if (scanned.length === 0) return [];
    const s = Math.max(1, rangeStart) - 1;
    const e = Math.max(s + 1, rangeEnd);
    return scanned.slice(s, e);
  }, [scanned, rangeStart, rangeEnd]);

  const totalSelectedBytes = useMemo(
    () => rangedInputs.reduce((acc, f) => acc + f.sizeBytes, 0),
    [rangedInputs],
  );

  const { data: estimate } = useQuery({
    queryKey: [
      "job-estimate",
      settings.asrProvider,
      settings.asrModel,
      settings.textProvider,
      settings.textModel,
      settings.outputTracks.join(","),
      settings.neverSendAudioToCloud,
      totalSelectedBytes,
      rangedInputs.length,
    ],
    queryFn: () => estimateJob(settings, totalSelectedBytes, rangedInputs.length),
    enabled: rangedInputs.length > 0,
  });

  const handleScanPaths = async (paths: string[], sourceRoot: string | null) => {
    try {
      const items = await scanJobInputs(
        paths,
        settings.includeSubfolders,
        settings.sortOrder,
        settings.outputDir || null,
      );
      if (items.length === 0) {
        toast.warning("No supported video files found.");
        return;
      }
      setScanned(items);
      setRangeStart(1);
      setRangeEnd(items.length);
      setSettings((prev) => ({
        ...prev,
        sourceRoot: sourceRoot ?? prev.sourceRoot,
      }));
      toast.success(`Loaded ${items.length} video${items.length === 1 ? "" : "s"}`);
    } catch (err) {
      toast.error(formatTauriError(err));
    }
  };

  const handlePickFiles = async () => {
    const picked = await openFileDialog({
      multiple: true,
      filters: [
        { name: "Videos", extensions: ["mp4", "mov", "mkv", "avi", "webm", "flv", "wmv", "m4v"] },
      ],
    });
    if (!picked) return;
    const list = Array.isArray(picked) ? picked : [picked];
    await handleScanPaths(list, null);
  };

  const handlePickFolder = async () => {
    const picked = await openFileDialog({ directory: true, multiple: false });
    if (!picked || Array.isArray(picked)) return;
    await handleScanPaths([picked], picked);
  };

  const handlePickOutputDir = async () => {
    const picked = await openFileDialog({ directory: true, multiple: false });
    if (!picked || Array.isArray(picked)) return;
    setSettings((prev) => ({ ...prev, outputDir: picked }));
  };

  const selectTemplate = (t: JobTemplate) => {
    setTemplateId(t.id);
    setSettings((prev) => {
      // Restore the saved model choice first so leaving "100% offline" undoes its override.
      const base: JobSettings = aiSettings
        ? {
            ...prev,
            asrProvider: aiSettings.batchAsrProvider,
            asrModel: aiSettings.batchAsrModel,
            textProvider: aiSettings.batchTextProvider,
            textModel: aiSettings.batchTextModel,
            fallbackTextProvider: aiSettings.batchFallbackTextProvider,
            fallbackTextModel: aiSettings.batchFallbackTextModel,
          }
        : prev;
      const next = t.apply(base);
      if (t.id === "offline") {
        return {
          ...next,
          asrProvider: "local_whisper",
          textProvider: suggestion?.offlineAltTextProvider ?? "local_translit",
          textModel: suggestion?.offlineAltTextModel ?? "rule-based",
          fallbackTextProvider: null,
          fallbackTextModel: null,
        };
      }
      return next;
    });
  };

  const removeStaged = (filePath: string) => {
    setScanned((prev) => {
      const next = prev.filter((f) => f.filePath !== filePath);
      setRangeEnd((end) => Math.min(Math.max(end, 1), Math.max(next.length, 1)));
      return next;
    });
  };

  const closeJobView = () => {
    setActiveJob(null);
    setActiveJobId(null);
  };

  const handleStartJob = async () => {
    if (rangedInputs.length === 0) {
      toast.error("Select files or a folder first");
      return;
    }
    if (settings.outputTracks.length === 0) {
      toast.error("Select at least one output track");
      return;
    }
    if (settings.formats.length === 0) {
      toast.error("Select at least one output format");
      return;
    }
    if (startBlocker) {
      toast.error(startBlocker);
      return;
    }
    setIsStarting(true);
    try {
      const specs: JobInputSpec[] = rangedInputs.map((f) => ({
        filePath: f.filePath,
        trimStartMs: null,
        trimEndMs: null,
      }));
      const job = await createJob(settings, specs);
      setScanned([]);
      setActiveJob(job);
      setActiveJobId(job.id);
      if (settings.alsoCreateProjects) {
        for (const spec of specs) {
          void importVideo(spec.filePath, settings.sourceLanguage, false).catch(() => undefined);
        }
      }
      await queryClient.invalidateQueries({ queryKey: ["jobs"] });
      toast.success(`Started job with ${specs.length} file${specs.length === 1 ? "" : "s"}`);
    } catch (err) {
      toast.error(formatTauriError(err));
    } finally {
      setIsStarting(false);
    }
  };

  const handleCopyItemText = async (item: JobItem) => {
    try {
      const segs = await getJobItemSegments(item.id);
      const text = segs.map((s) => s.enText ?? s.hinglishText ?? s.origText).join(" ");
      await navigator.clipboard.writeText(text);
      toast.success(`Copied transcript for ${item.filename}`);
    } catch (err) {
      toast.error(formatTauriError(err));
    }
  };

  const handleCopyAll = async () => {
    if (!activeJob) return;
    const doneItems = activeJob.items.filter((i) => i.status === "done");
    const parts: string[] = [];
    for (const it of doneItems) {
      const segs = await getJobItemSegments(it.id);
      parts.push(`--- ${it.filename} ---\n${segs.map((s) => s.enText ?? s.hinglishText ?? s.origText).join("\n")}`);
    }
    await navigator.clipboard.writeText(parts.join("\n\n"));
    toast.success(`Copied ${doneItems.length} transcripts`);
  };

  const handleReexport = async () => {
    if (!activeJob) return;
    try {
      const paths = await reexportJob(activeJob.id, reexportFormats, reexportCombine, null);
      const fresh = await getJob(activeJob.id);
      setActiveJob(fresh);
      setReexportOpen(false);
      toast.success(`Re-exported ${paths.length} merged/manifest outputs`);
    } catch (err) {
      toast.error(formatTauriError(err));
    }
  };

  const toggleTrack = (track: OutputTrack) => {
    setSettings((prev) => ({
      ...prev,
      outputTracks: prev.outputTracks.includes(track)
        ? prev.outputTracks.filter((t) => t !== track)
        : [...prev.outputTracks, track],
    }));
  };

  const toggleFormat = (fmt: JobOutputFormat) => {
    setSettings((prev) => ({
      ...prev,
      formats: prev.formats.includes(fmt)
        ? prev.formats.filter((f) => f !== fmt)
        : [...prev.formats, fmt],
    }));
  };

  const asrReady =
    settings.asrProvider === "local_whisper"
      ? whisperModels.some((m) => m.id === settings.asrModel && m.downloaded)
      : providers.some((p) => p.id === settings.asrProvider && (!p.requiresKey || p.configured));
  const textProviderInfo = providers.find((p) => p.id === settings.textProvider);
  const translatorOk = textProviderInfo ? !textProviderInfo.requiresKey || textProviderInfo.configured : true;
  const translatorCanEnglish = translatorOk && canTranslateToEnglish(settings.textProvider);
  const translatorLabel = textProviderInfo?.label ?? settings.textProvider;
  const wantsEnglish = settings.outputTracks.some((t) => t === "en_simple" || t === "en_faithful");

  const startBlocker: string | null =
    whisperModels.length > 0 && !asrReady
      ? `The speech model "${settings.asrModel}" is not downloaded. Open Change models \u2192 Model Library and download it.`
      : wantsEnglish && !translatorCanEnglish
        ? "English output needs a translator with a saved API key (e.g. Google Gemini). The offline rule-based mode can only write Hinglish letters."
        : null;

  const isRunning = activeJob?.status === "running" || activeJob?.status === "queued";
  const isPaused = activeJob?.status === "paused";

  const showEmpty = scanned.length === 0 && !activeJob;

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-xl font-bold text-white flex items-center gap-2">
            <Layers className="w-5 h-5 text-indigo-400" />
            Extract &amp; Translate
          </h2>
          <p className="text-xs text-zinc-400">
            One durable workspace for a single video or an entire folder — VAD speech filter, sentence-aware cues, local or cloud AI
          </p>
        </div>

        <div className="flex items-center gap-2 flex-wrap">
          <button
            type="button"
            onClick={() => openSettings("batch")}
            className="inline-flex items-center gap-2 rounded-full border border-zinc-800 bg-zinc-900/80 px-3 py-1.5 text-[11px] text-zinc-300 hover:border-indigo-500/50 hover:text-white transition-colors cursor-pointer"
          >
            <span>
              ASR: <strong className="text-white">{settings.asrModel}</strong>
            </span>
            <span className="text-zinc-600">&middot;</span>
            <span>
              Translate: <strong className="text-white">{settings.textProvider}</strong>
            </span>
          </button>
          <ProviderComparePopover />
          <Button size="sm" variant="secondary" onClick={() => void handlePickFiles()}>
            <Upload className="w-3.5 h-3.5" /> Pick Files
          </Button>
          <Button size="sm" variant="secondary" onClick={() => void handlePickFolder()}>
            <FolderOpen className="w-3.5 h-3.5" /> Pick Folder
          </Button>
        </div>
      </div>

      {showEmpty ? (
        <Card
          onDragOver={(e) => {
            e.preventDefault();
            setIsDragOver(true);
          }}
          onDragLeave={() => setIsDragOver(false)}
          onDrop={(e) => {
            e.preventDefault();
            setIsDragOver(false);
            toast.info("Use Pick Files or Pick Folder to grant native access to media paths.");
          }}
          className={`p-12 border-dashed border-2 text-center space-y-5 transition-colors ${
            isDragOver ? "border-indigo-500 bg-indigo-950/20" : "border-zinc-800 bg-zinc-950/60"
          }`}
        >
          <div className="mx-auto h-14 w-14 rounded-2xl bg-indigo-500/15 border border-indigo-500/30 flex items-center justify-center text-indigo-400">
            <Layers className="w-7 h-7" />
          </div>
          <div className="space-y-1.5 max-w-md mx-auto">
            <h3 className="text-base font-bold text-white">Drop videos or pick a folder</h3>
            <p className="text-xs text-zinc-400">
              Handles 1 video or 100+ with background music filtering, multi-window Hindi/Hinglish detection,
              and pixel-clean sentence-aware exports.
            </p>
          </div>
          <div className="flex items-center justify-center gap-3">
            <Button onClick={() => void handlePickFiles()}>
              <Upload className="w-4 h-4" /> Pick Files
            </Button>
            <Button variant="secondary" onClick={() => void handlePickFolder()}>
              <FolderOpen className="w-4 h-4" /> Pick Folder
            </Button>
          </div>

          {aiSettings && aiSettings.recentFolders.length > 0 && (
            <div className="pt-4 border-t border-zinc-800/80 max-w-lg mx-auto space-y-2">
              <div className="text-[11px] font-semibold uppercase tracking-wider text-zinc-500">
                Recent Folders
              </div>
              <div className="flex flex-col gap-1.5">
                {aiSettings.recentFolders.map((folder) => (
                  <button
                    key={folder}
                    type="button"
                    onClick={() => void handleScanPaths([folder], folder)}
                    className="flex items-center gap-2 rounded-lg border border-zinc-800 bg-zinc-900/60 px-3 py-1.5 text-left font-mono text-[11px] text-zinc-300 hover:border-indigo-500/40 hover:text-white cursor-pointer truncate"
                  >
                    <FolderOpen className="w-3.5 h-3.5 text-indigo-400 shrink-0" />
                    <span className="truncate">{folder}</span>
                  </button>
                ))}
              </div>
            </div>
          )}
        </Card>
      ) : (
        <div className="flex gap-4 items-start">
          {/* Collapsible left setup panel */}
          <Card
            className={`shrink-0 transition-all duration-200 bg-zinc-950/90 border-zinc-800 overflow-hidden ${
              panelOpen ? "w-96 p-4 space-y-4" : "w-10 p-2"
            }`}
          >
            <div className="flex items-center justify-between">
              {panelOpen && (
                <span className="text-xs font-bold uppercase tracking-wider text-zinc-300">
                  Job Setup
                </span>
              )}
              <button
                type="button"
                onClick={() => setPanelOpen((v) => !v)}
                className="p-1 rounded-md text-zinc-400 hover:text-white hover:bg-zinc-800 cursor-pointer"
                title={panelOpen ? "Collapse setup" : "Expand setup"}
              >
                {panelOpen ? <ChevronLeft className="w-4 h-4" /> : <ChevronRight className="w-4 h-4" />}
              </button>
            </div>

            {panelOpen && (
              <div className="space-y-5 text-xs">
                {/* STEP 1 — models */}
                <section className="space-y-2">
                  <StepTitle n={1} title="Check your models" />
                  <div className="rounded-xl border border-zinc-800 bg-zinc-900/60 p-3 space-y-3">
                    <div className="space-y-1">
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-[11px] font-semibold text-zinc-200">Speech &rarr; text</span>
                        <StatusPill ok={asrReady} okText="Ready" badText="Not downloaded" />
                      </div>
                      <div className="font-mono text-[11px] text-white truncate">{settings.asrModel}</div>
                      <Hint>
                        Listens to the audio and writes down what is said. Recommended:{" "}
                        <b className="text-zinc-300">large-v3-turbo-q5_0</b> (fast, fits 3&ndash;6 GB GPUs).
                        Download it in Settings &rarr; Model Library.
                      </Hint>
                    </div>
                    <div className="space-y-1 border-t border-zinc-800 pt-2.5">
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-[11px] font-semibold text-zinc-200">Translator</span>
                        <StatusPill
                          ok={translatorOk}
                          okText={translatorCanEnglish ? "Ready" : "Hinglish only"}
                          badText="No API key"
                          warn={translatorOk && !translatorCanEnglish}
                        />
                      </div>
                      <div className="font-mono text-[11px] text-white truncate">
                        {translatorLabel} &middot; {settings.textModel}
                      </div>
                      <Hint>
                        Turns the written Hindi into English or Hinglish. Recommended:{" "}
                        <b className="text-zinc-300">Google Gemini &middot; gemini-2.5-flash-lite</b> (about $0.01
                        per hour of video). &ldquo;Rule-based&rdquo; works offline but can only write Hinglish
                        letters, never English.
                      </Hint>
                    </div>
                    <Button
                      size="sm"
                      variant="secondary"
                      className="w-full"
                      onClick={() => openSettings("batch")}
                    >
                      <Settings2 className="w-3.5 h-3.5" /> Change models / add API key
                    </Button>
                  </div>
                </section>

                {/* STEP 2 — template */}
                <section className="space-y-2">
                  <StepTitle n={2} title="What do you want to get?" />
                  <div className="space-y-1.5">
                    {JOB_TEMPLATES.map((t) => {
                      const selected = templateId === t.id;
                      const blocked = t.needsTranslator && !translatorCanEnglish;
                      return (
                        <button
                          key={t.id}
                          type="button"
                          onClick={() => selectTemplate(t)}
                          className={`w-full text-left rounded-xl border px-3 py-2.5 transition-colors cursor-pointer ${
                            selected
                              ? "border-indigo-500 bg-indigo-950/40 ring-1 ring-indigo-500/60"
                              : "border-zinc-800 bg-zinc-900/50 hover:border-zinc-600"
                          }`}
                        >
                          <div className="flex items-center gap-2">
                            <span
                              className={`h-3.5 w-3.5 shrink-0 rounded-full border-2 ${
                                selected ? "border-indigo-400 bg-indigo-400" : "border-zinc-600"
                              }`}
                            />
                            <span className={`text-[12px] font-semibold ${selected ? "text-white" : "text-zinc-200"}`}>
                              {t.title}
                            </span>
                            {t.id === "english_text" && (
                              <span className="ml-auto text-[9px] font-semibold uppercase tracking-wide text-emerald-400">
                                Popular
                              </span>
                            )}
                          </div>
                          <p className="mt-1 pl-5.5 text-[10.5px] leading-snug text-zinc-400">{t.summary}</p>
                          {selected && (
                            <ul className="mt-1.5 pl-5.5 space-y-0.5 text-[10px] text-zinc-300 list-disc list-inside">
                              {t.details.map((d) => (
                                <li key={d}>{d}</li>
                              ))}
                            </ul>
                          )}
                          {selected && blocked && (
                            <p className="mt-2 ml-5.5 rounded-lg border border-red-500/40 bg-red-950/30 px-2 py-1.5 text-[10px] text-red-300">
                              English needs a translator. Click &ldquo;Change models / add API key&rdquo; above and
                              pick Google Gemini (or DeepSeek) after saving its key.
                            </p>
                          )}
                        </button>
                      );
                    })}
                  </div>
                </section>

                {/* Custom-only settings */}
                {templateId === "custom" && (
                  <section className="space-y-4 rounded-xl border border-indigo-500/30 bg-indigo-950/10 p-3">
                    <div className="space-y-2">
                      <div className="text-[11px] font-semibold text-zinc-200">Languages to write</div>
                      <Hint>Tick every version you want. Each one becomes its own file.</Hint>
                      <div className="space-y-1.5">
                        {(
                          [
                            ["original", "Original", "Exactly what was said, in its own script (Hindi in Devanagari)"],
                            ["en_simple", "English (simple)", "Easy everyday English — needs a translator"],
                            ["en_faithful", "English (faithful)", "Closer word-for-word English — needs a translator"],
                            ["hinglish", "Hinglish (Roman)", "Hindi words in English letters, e.g. \u201caap kaise ho\u201d"],
                          ] as const
                        ).map(([id, label, help]) => (
                          <label key={id} className="flex items-start gap-2 cursor-pointer">
                            <input
                              type="checkbox"
                              className="mt-0.5"
                              checked={settings.outputTracks.includes(id)}
                              onChange={() => toggleTrack(id)}
                            />
                            <span>
                              <span className="block text-[11px] text-zinc-200">{label}</span>
                              <Hint>{help}</Hint>
                            </span>
                          </label>
                        ))}
                      </div>
                    </div>

                    <div className="space-y-2 border-t border-zinc-800/80 pt-3">
                      <div className="text-[11px] font-semibold text-zinc-200">Spoken language</div>
                      <div className="grid grid-cols-2 gap-2">
                        <label className="space-y-1">
                          <span className="text-[10px] text-zinc-400">Language in the video</span>
                          <select
                            value={settings.sourceLanguage}
                            onChange={(e) => setSettings({ ...settings, sourceLanguage: e.target.value })}
                            className={selectCls}
                          >
                            {languages.map((l) => (
                              <option key={l.code} value={l.code}>
                                {l.name}
                              </option>
                            ))}
                          </select>
                        </label>
                        <label className="space-y-1">
                          <span className="text-[10px] text-zinc-400">If unsure, assume</span>
                          <select
                            value={settings.expectedLanguage}
                            onChange={(e) => setSettings({ ...settings, expectedLanguage: e.target.value })}
                            className={selectCls}
                          >
                            <option value="hi">Hindi (hi)</option>
                            <option value="en">English (en)</option>
                            <option value="ur">Urdu (ur)</option>
                          </select>
                        </label>
                      </div>
                      <Hint>
                        &ldquo;Auto-detect&rdquo; listens to a few parts of each video. If detection is not sure, the
                        &ldquo;assume&rdquo; language is used.
                      </Hint>
                    </div>

                    <div className="space-y-2 border-t border-zinc-800/80 pt-3">
                      <div className="text-[11px] font-semibold text-zinc-200">Translation</div>
                      <div className="grid grid-cols-2 gap-2">
                        <label className="space-y-1">
                          <span className="text-[10px] text-zinc-400">English style</span>
                          <select
                            value={settings.translationStyle}
                            onChange={(e) =>
                              setSettings({ ...settings, translationStyle: e.target.value as TranslationStyle })
                            }
                            className={selectCls}
                          >
                            <option value="simple">Simple</option>
                            <option value="natural">Natural</option>
                            <option value="literal">Literal</option>
                          </select>
                        </label>
                        <label className="space-y-1">
                          <span className="text-[10px] text-zinc-400">Skip first (seconds)</span>
                          <input
                            type="number"
                            min={0}
                            value={settings.skipFirstSec}
                            onChange={(e) =>
                              setSettings({ ...settings, skipFirstSec: Math.max(0, Number(e.target.value) || 0) })
                            }
                            className={selectCls}
                          />
                        </label>
                      </div>
                      <Hint>
                        Simple = short plain sentences. Natural = sounds like a native speaker. Literal = stays close
                        to the original wording. &ldquo;Skip first&rdquo; ignores an intro, e.g. 5 skips a 5-second jingle.
                      </Hint>
                      <input
                        type="text"
                        placeholder="Names to keep as-is, e.g. Aptitude India, Ravi"
                        value={settings.glossary}
                        onChange={(e) => setSettings({ ...settings, glossary: e.target.value })}
                        className={inputCls}
                      />
                      <Hint>Glossary: names or brand words the translator must not change. Separate with commas.</Hint>
                    </div>

                    <div className="space-y-2 border-t border-zinc-800/80 pt-3">
                      <div className="text-[11px] font-semibold text-zinc-200">Background music</div>
                      <label className="flex items-start gap-2 cursor-pointer">
                        <input
                          type="checkbox"
                          className="mt-0.5"
                          checked={settings.musicFilter}
                          onChange={(e) => setSettings({ ...settings, musicFilter: e.target.checked })}
                        />
                        <span>
                          <span className="block text-[11px] text-zinc-200">Reduce background music</span>
                          <Hint>Cuts bass and hiss so the voice is clearer. Keep it on for reels and vlogs.</Hint>
                        </span>
                      </label>
                      <label className="space-y-1 block">
                        <span className="text-[10px] text-zinc-400">How strict to be about what counts as speech</span>
                        <select
                          value={settings.vadSensitivity}
                          onChange={(e) =>
                            setSettings({ ...settings, vadSensitivity: e.target.value as VadSensitivity })
                          }
                          className={selectCls}
                        >
                          <option value="low">Strict — loud music, ignore quiet parts</option>
                          <option value="medium">Balanced (recommended)</option>
                          <option value="high">Loose — keep soft or whispered speech</option>
                        </select>
                      </label>
                    </div>

                    <div className="space-y-2 border-t border-zinc-800/80 pt-3">
                      <div className="text-[11px] font-semibold text-zinc-200">File types</div>
                      <div className="space-y-1.5">
                        {(
                          [
                            ["srt", ".srt", "Subtitles for YouTube, VLC and most players"],
                            ["vtt", ".vtt", "Subtitles for web players"],
                            ["ass", ".ass", "Styled subtitles (fonts, colours)"],
                            ["txt_timed", ".txt with times", "Text with a time before each line"],
                            ["txt_clean", ".txt clean", "Plain paragraphs, no times"],
                            ["json", ".json", "For developers / other tools"],
                          ] as const
                        ).map(([id, label, help]) => (
                          <label key={id} className="flex items-start gap-2 cursor-pointer">
                            <input
                              type="checkbox"
                              className="mt-0.5"
                              checked={settings.formats.includes(id)}
                              onChange={() => toggleFormat(id)}
                            />
                            <span className="text-[11px] text-zinc-200">
                              {label} <span className="text-[10px] text-zinc-500">&mdash; {help}</span>
                            </span>
                          </label>
                        ))}
                      </div>
                      <div className="grid grid-cols-2 gap-2 pt-1">
                        <label className="space-y-1">
                          <span className="text-[10px] text-zinc-400">Files</span>
                          <select
                            value={settings.combineMode}
                            onChange={(e) => setSettings({ ...settings, combineMode: e.target.value as CombineMode })}
                            className={selectCls}
                          >
                            <option value="separate">One per video</option>
                            <option value="merged">One merged file</option>
                            <option value="both">Both</option>
                          </select>
                        </label>
                        <label className="space-y-1">
                          <span className="text-[10px] text-zinc-400">Times in .txt</span>
                          <select
                            value={settings.timestampStyle}
                            onChange={(e) =>
                              setSettings({ ...settings, timestampStyle: e.target.value as TimestampStyle })
                            }
                            className={selectCls}
                          >
                            <option value="full_ms">00:01:05.250</option>
                            <option value="short_mm_ss">[01:05]</option>
                            <option value="none">No times</option>
                          </select>
                        </label>
                      </div>
                      <Hint>
                        &ldquo;One merged file&rdquo; puts every video into a single file, one after another.
                        Subtitle files (.srt/.vtt/.ass) always keep their times.
                      </Hint>
                    </div>
                  </section>
                )}

                {/* STEP 3 — which files & where */}
                <section className="space-y-2">
                  <StepTitle n={3} title="Which files, and where to save" />
                  <div className="grid grid-cols-3 gap-1.5">
                    <label className="space-y-0.5">
                      <span className="text-[10px] text-zinc-400">Order by</span>
                      <select
                        value={settings.sortOrder}
                        onChange={(e) => setSettings({ ...settings, sortOrder: e.target.value as InputSortOrder })}
                        className={selectCls}
                      >
                        <option value="name">Name</option>
                        <option value="date">Date</option>
                        <option value="size">Size</option>
                      </select>
                    </label>
                    <label className="space-y-0.5">
                      <span className="text-[10px] text-zinc-400">From #</span>
                      <input
                        type="number"
                        min={1}
                        value={rangeStart}
                        onChange={(e) => setRangeStart(Math.max(1, Number(e.target.value) || 1))}
                        className={selectCls}
                      />
                    </label>
                    <label className="space-y-0.5">
                      <span className="text-[10px] text-zinc-400">To #</span>
                      <input
                        type="number"
                        min={1}
                        value={rangeEnd}
                        onChange={(e) => setRangeEnd(Math.max(1, Number(e.target.value) || 1))}
                        className={selectCls}
                      />
                    </label>
                  </div>
                  <Hint>
                    Numbers match the list on the right. Tip: From 1 To 2 first for a quick test, then run the rest.
                  </Hint>
                  <label className="flex items-start gap-2 cursor-pointer">
                    <input
                      type="checkbox"
                      className="mt-0.5"
                      checked={settings.forceReprocess}
                      onChange={(e) => setSettings({ ...settings, forceReprocess: e.target.checked })}
                    />
                    <span>
                      <span className="block text-[11px] text-zinc-200">Redo videos that are already done</span>
                      <Hint>Off = videos marked &ldquo;Done before&rdquo; are skipped to save time and money.</Hint>
                    </span>
                  </label>
                  <label className="flex items-start gap-2 cursor-pointer">
                    <input
                      type="checkbox"
                      className="mt-0.5"
                      checked={settings.alsoCreateProjects}
                      onChange={(e) => setSettings({ ...settings, alsoCreateProjects: e.target.checked })}
                    />
                    <span>
                      <span className="block text-[11px] text-zinc-200">Also open each video in the editor</span>
                      <Hint>Adds every video to Projects so you can style and burn in subtitles later.</Hint>
                    </span>
                  </label>
                  <div className="space-y-1">
                    <span className="text-[10px] text-zinc-400">Save files to</span>
                    <div className="flex gap-1.5">
                      <input
                        type="text"
                        placeholder="Default: <video folder>/SubtitleStudio Output"
                        value={settings.outputDir}
                        onChange={(e) => setSettings({ ...settings, outputDir: e.target.value })}
                        className={`${inputCls} flex-1 font-mono truncate`}
                      />
                      <Button size="sm" variant="secondary" className="h-7 px-2" onClick={() => void handlePickOutputDir()}>
                        <FolderOpen className="w-3 h-3" />
                      </Button>
                    </div>
                  </div>
                </section>

                {estimate && (
                  <div className="p-2.5 rounded-xl bg-zinc-900/90 border border-zinc-800 space-y-1 text-[11px]">
                    <div className="flex justify-between text-zinc-300">
                      <span>Speech to process</span>
                      <span className="font-semibold text-white">{estimate.estSpeechMinutes} min</span>
                    </div>
                    <div className="flex justify-between text-zinc-300">
                      <span>Rough time &middot; cost</span>
                      <span className="font-semibold text-white">
                        {formatDuration(estimate.estDurationSec * 1000)} &middot; ${estimate.estCostUsd.toFixed(3)}
                      </span>
                    </div>
                    {estimate.notes.map((n, i) => (
                      <div key={i} className="text-[10px] text-amber-300/90 leading-snug">
                        {n}
                      </div>
                    ))}
                  </div>
                )}

                {startBlocker && (
                  <p className="rounded-lg border border-red-500/40 bg-red-950/30 px-2.5 py-2 text-[10.5px] text-red-300">
                    {startBlocker}
                  </p>
                )}

                <Button
                  className="w-full"
                  disabled={rangedInputs.length === 0 || isStarting || startBlocker !== null}
                  onClick={() => void handleStartJob()}
                >
                  {isStarting ? <Loader2 className="w-4 h-4 animate-spin" /> : <Play className="w-4 h-4" />}
                  Start ({rangedInputs.length} file{rangedInputs.length === 1 ? "" : "s"})
                </Button>
              </div>
            )}
          </Card>

          {/* Main Queue Table */}
          <div className="flex-1 min-w-0 space-y-3">
            {/* Pending scanned preview */}
            {scanned.length > 0 && (
              <Card className="p-4 space-y-2.5 bg-zinc-950/90 border-indigo-500/40">
                <div className="flex items-center justify-between gap-2 text-xs">
                  <div className="min-w-0">
                    <div className="font-semibold text-white">
                      Files to process: {rangedInputs.length} of {scanned.length} (
                      {formatSize(totalSelectedBytes)})
                    </div>
                    <div className="text-[10px] text-zinc-500">
                      Greyed rows are outside your From/To range. Click &times; to remove a file.
                    </div>
                  </div>
                  <Button size="sm" variant="ghost" onClick={() => setScanned([])}>
                    <X className="w-3.5 h-3.5" /> Clear all
                  </Button>
                </div>
                <div className="max-h-72 overflow-y-auto divide-y divide-zinc-800/80 border border-zinc-800 rounded-xl">
                  {scanned.map((f, idx) => {
                    const n = idx + 1;
                    const inRange = n >= rangeStart && n <= rangeEnd;
                    return (
                      <div
                        key={f.filePath}
                        className={`px-3 py-1.5 flex items-center justify-between gap-2 text-xs ${
                          inRange ? "" : "opacity-40"
                        }`}
                        title={f.filePath}
                      >
                        <div className="min-w-0 flex items-center gap-2">
                          <span className="font-mono text-[10px] text-zinc-500 w-7">#{n}</span>
                          <span className="text-zinc-200 truncate">{f.filename}</span>
                        </div>
                        <div className="flex items-center gap-2 shrink-0">
                          {f.alreadyDone && <Badge variant="success">Done before</Badge>}
                          <span className="font-mono text-[10px] text-zinc-500">{formatSize(f.sizeBytes)}</span>
                          <button
                            type="button"
                            onClick={() => removeStaged(f.filePath)}
                            className="rounded-md p-1 text-zinc-500 hover:bg-red-950/40 hover:text-red-400 cursor-pointer"
                            title="Remove this file"
                            aria-label={`Remove ${f.filename}`}
                          >
                            <X className="w-3.5 h-3.5" />
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>
              </Card>
            )}

            {/* Active / persisted job header & table */}
            {activeJob && (
              <Card className="p-4 space-y-4 bg-zinc-950/90 border-zinc-800">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div className="space-y-1 min-w-0">
                    <div className="flex items-center gap-2 flex-wrap">
                      <Badge
                        variant={
                          activeJob.status === "completed"
                            ? "success"
                            : activeJob.status === "failed" || activeJob.status === "cancelled"
                              ? "destructive"
                              : activeJob.status === "paused"
                                ? "warning"
                                : "default"
                        }
                      >
                        {isRunning && <Loader2 className="w-3 h-3 animate-spin" />}
                        {activeJob.status.toUpperCase()}
                      </Badge>
                      <span className="text-xs font-semibold text-white">
                        {activeJob.doneCount}/{activeJob.totalItems} done
                        {activeJob.skippedCount > 0 ? ` · ${activeJob.skippedCount} skipped` : ""}
                        {activeJob.failedCount > 0 ? ` · ${activeJob.failedCount} failed` : ""}
                      </span>
                      <span className="text-[11px] font-mono text-zinc-500">
                        Elapsed {formatDuration(activeJob.elapsedMs)}
                        {activeJob.etaMs && activeJob.etaMs > 0
                          ? ` · ETA ${formatDuration(activeJob.etaMs)}`
                          : ""}
                      </span>
                    </div>
                    <div className="w-full max-w-md h-1.5 bg-zinc-800 rounded-full overflow-hidden">
                      <div
                        className="h-full bg-indigo-500 transition-all duration-300"
                        style={{ width: `${activeJob.overallPct}%` }}
                      />
                    </div>
                  </div>

                  <div className="flex items-center gap-1.5 flex-wrap">
                    {isRunning && (
                      <Button size="sm" variant="secondary" onClick={() => void pauseJob(activeJob.id)}>
                        <Pause className="w-3.5 h-3.5" /> Pause
                      </Button>
                    )}
                    {isPaused && (
                      <Button size="sm" onClick={() => void resumeJob(activeJob.id)}>
                        <Play className="w-3.5 h-3.5" /> Resume
                      </Button>
                    )}
                    {(isRunning || isPaused) && (
                      <Button size="sm" variant="destructive" onClick={() => void cancelJob(activeJob.id)}>
                        <Square className="w-3.5 h-3.5" /> Cancel
                      </Button>
                    )}
                    {!isRunning && (
                      <Button size="sm" variant="ghost" onClick={closeJobView} title="Hide this job">
                        <X className="w-3.5 h-3.5" /> Close
                      </Button>
                    )}
                    {savedJobs.length > 1 && (
                      <select
                        value={activeJob.id}
                        onChange={(e) => {
                          const target = savedJobs.find((j) => j.id === e.target.value);
                          if (target) {
                            setActiveJob(target);
                            setActiveJobId(target.id);
                          }
                        }}
                        className="rounded-lg bg-zinc-900 border border-zinc-700 px-2 py-1 text-[11px] text-zinc-200"
                      >
                        {savedJobs.map((j) => (
                          <option key={j.id} value={j.id}>
                            Job {j.createdAt.slice(11, 19)} ({j.totalItems} files)
                          </option>
                        ))}
                      </select>
                    )}
                  </div>
                </div>

                {/* Results bar */}
                <div className="flex flex-wrap items-center justify-between gap-2 pt-2 border-t border-zinc-800/80 text-xs">
                  <div className="flex items-center gap-2 flex-wrap">
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => void revealInExplorer(activeJob.settings.outputDir)}
                    >
                      <FolderOpen className="w-3.5 h-3.5" /> Open Output Folder
                    </Button>
                    <Button size="sm" variant="secondary" onClick={() => setReexportOpen((v) => !v)}>
                      <RefreshCw className="w-3.5 h-3.5" /> Re-export Formats
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => void handleCopyAll()}>
                      <Copy className="w-3.5 h-3.5" /> Copy All
                    </Button>
                  </div>
                  <span className="font-mono text-[10px] text-zinc-500 truncate max-w-xs">
                    {activeJob.settings.outputDir}
                  </span>
                </div>

                {reexportOpen && (
                  <div className="p-3 rounded-xl border border-zinc-800 bg-zinc-900/70 flex flex-wrap items-center justify-between gap-3 text-xs">
                    <div className="flex items-center gap-2.5 flex-wrap">
                      {(["srt", "vtt", "ass", "txt_timed", "txt_clean", "json"] as const).map((f) => (
                        <label key={f} className="flex items-center gap-1 cursor-pointer">
                          <input
                            type="checkbox"
                            checked={reexportFormats.includes(f)}
                            onChange={() =>
                              setReexportFormats((prev) =>
                                prev.includes(f) ? prev.filter((x) => x !== f) : [...prev, f],
                              )
                            }
                          />
                          {f}
                        </label>
                      ))}
                      <select
                        value={reexportCombine}
                        onChange={(e) => setReexportCombine(e.target.value as CombineMode)}
                        className="rounded-lg bg-zinc-950 border border-zinc-700 px-2 py-1 text-[11px]"
                      >
                        <option value="separate">Separate</option>
                        <option value="merged">Merged</option>
                        <option value="both">Both</option>
                      </select>
                    </div>
                    <Button size="sm" onClick={() => void handleReexport()}>
                      Export Now (0 re-transcribe)
                    </Button>
                  </div>
                )}

                {activeJob.items.length === 0 && (
                  <p className="rounded-xl border border-zinc-800 px-3 py-4 text-center text-[11px] text-zinc-500">
                    This job has no files left. Click Close, then Pick Files or Pick Folder.
                  </p>
                )}

                {/* Item rows */}
                <div className="divide-y divide-zinc-800/80 border border-zinc-800 rounded-xl overflow-hidden">
                  {activeJob.items.map((item) => {
                    const isItemRunning = item.status === "running";
                    const isDone = item.status === "done";
                    const isSkipped = item.status === "skipped";
                    const isFailed = item.status === "failed";
                    return (
                      <div key={item.id} className="p-3 bg-zinc-950/60 hover:bg-zinc-900/40 space-y-2">
                        <div className="flex items-center justify-between gap-3 flex-wrap">
                          <div className="min-w-0 flex-1 space-y-1">
                            <div className="flex items-center gap-2 flex-wrap">
                              <span className="text-xs font-semibold text-white truncate">
                                {item.filename}
                              </span>
                              <span className="font-mono text-[10px] text-zinc-500">
                                {formatDuration(item.durationMs)}
                              </span>
                              {item.detectedLanguage && (
                                <Badge variant="default">
                                  {item.detectedLanguage.toUpperCase()}
                                  {item.langConfidence !== null
                                    ? ` ${Math.round(item.langConfidence * 100)}%`
                                    : ""}
                                </Badge>
                              )}
                              {item.modelUsed && (
                                <span className="font-mono text-[10px] text-zinc-500">
                                  {item.modelUsed}
                                </span>
                              )}
                            </div>

                            <div className="flex items-center gap-2">
                              <div className="w-40 h-1.5 bg-zinc-800 rounded-full overflow-hidden">
                                <div
                                  className={`h-full transition-all duration-200 ${
                                    isDone
                                      ? "bg-emerald-500"
                                      : isSkipped
                                        ? "bg-amber-500"
                                        : isFailed
                                          ? "bg-red-500"
                                          : "bg-indigo-500"
                                  }`}
                                  style={{ width: `${item.progressPct}%` }}
                                />
                              </div>
                              <span
                                className={`text-[11px] flex items-center gap-1 ${
                                  isDone
                                    ? "text-emerald-400"
                                    : isSkipped
                                      ? "text-amber-400"
                                      : isFailed
                                        ? "text-red-400"
                                        : "text-zinc-400"
                                }`}
                              >
                                {isItemRunning && <Loader2 className="w-3 h-3 animate-spin" />}
                                {isDone && <CheckCircle2 className="w-3 h-3" />}
                                {isSkipped && <AlertTriangle className="w-3 h-3" />}
                                {item.stageLabel}
                                {isDone ? ` (${item.cueCount} cues)` : ""}
                              </span>
                            </div>
                          </div>

                          <div className="flex items-center gap-1 shrink-0">
                            {isDone && (
                              <>
                                <Button
                                  size="sm"
                                  variant="secondary"
                                  onClick={() => setPreviewItem(item)}
                                  title="Preview synced video & subtitles"
                                >
                                  <Eye className="w-3.5 h-3.5" />
                                </Button>
                                <Button
                                  size="sm"
                                  variant="ghost"
                                  onClick={() => void handleCopyItemText(item)}
                                  title="Copy text"
                                >
                                  <Copy className="w-3.5 h-3.5" />
                                </Button>
                                {item.outputFiles[0] && (
                                  <Button
                                    size="sm"
                                    variant="ghost"
                                    onClick={() => void revealInExplorer(item.outputFiles[0] ?? "")}
                                    title="Reveal output"
                                  >
                                    <FolderOpen className="w-3.5 h-3.5" />
                                  </Button>
                                )}
                              </>
                            )}
                            {isFailed && (
                              <>
                                <Button
                                  size="sm"
                                  variant="secondary"
                                  onClick={() => void retryJobItem(item.id)}
                                >
                                  <RotateCcw className="w-3 h-3" /> Retry
                                </Button>
                                <Button
                                  size="sm"
                                  variant="ghost"
                                  onClick={() =>
                                    setExpandedErrorId(expandedErrorId === item.id ? null : item.id)
                                  }
                                >
                                  Details
                                </Button>
                              </>
                            )}
                            {!isItemRunning && (
                              <Button
                                size="sm"
                                variant="ghost"
                                onClick={() => {
                                  void removeJobItem(item.id).then(() =>
                                    getJob(activeJob.id).then(setActiveJob),
                                  );
                                }}
                                title="Remove row"
                              >
                                <Trash2 className="w-3.5 h-3.5 text-zinc-500 hover:text-red-400" />
                              </Button>
                            )}
                          </div>
                        </div>

                        {expandedErrorId === item.id && item.errorMessage && (
                          <pre className="p-2.5 rounded-lg bg-red-950/30 border border-red-500/30 text-[11px] font-mono text-red-300 whitespace-pre-wrap">
                            {item.errorMessage}
                          </pre>
                        )}
                      </div>
                    );
                  })}
                </div>
              </Card>
            )}
          </div>
        </div>
      )}

      <JobPreviewDrawer item={previewItem} onClose={() => setPreviewItem(null)} />
    </div>
  );
}
