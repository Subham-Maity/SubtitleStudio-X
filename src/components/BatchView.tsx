import { useEffect, useMemo, useState } from "react";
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
  Sparkles,
  Square,
  Trash2,
  Upload,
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
  ProcessingPreset,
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
  const [settings, setSettings] = useState<JobSettings>(defaultJobSettings);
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
    if (activeJob || savedJobs.length === 0) return;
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

  const applyPreset = (preset: ProcessingPreset) => {
    setSettings((prev) => {
      switch (preset) {
        case "fast":
          return { ...prev, preset, musicFilter: true, vadSensitivity: "medium" };
        case "max_accuracy":
          return {
            ...prev,
            preset,
            asrProvider: "local_whisper",
            asrModel: "large-v3",
            musicFilter: true,
            vadSensitivity: "low",
          };
        case "all_offline":
          return {
            ...prev,
            preset,
            asrProvider: "local_whisper",
            asrModel: "large-v3-turbo-q5_0",
            textProvider: suggestion?.offlineAltTextProvider ?? "local_translit",
            textModel: suggestion?.offlineAltTextModel ?? "rule-based",
            neverSendAudioToCloud: true,
          };
        case "cheapest_cloud":
          return {
            ...prev,
            preset,
            asrProvider: "local_whisper",
            asrModel: "large-v3-turbo-q5_0",
            textProvider: "gemini",
            textModel: "gemini-2.5-flash-lite",
            neverSendAudioToCloud: true,
          };
        default:
          return { ...prev, preset };
      }
    });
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
    setIsStarting(true);
    try {
      const specs: JobInputSpec[] = rangedInputs.map((f) => ({
        filePath: f.filePath,
        trimStartMs: null,
        trimEndMs: null,
      }));
      const job = await createJob(settings, specs);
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
              panelOpen ? "w-80 p-4 space-y-4" : "w-10 p-2"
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
              <div className="space-y-4 text-xs">
                {suggestion && (
                  <div className="p-3 rounded-xl border border-indigo-500/30 bg-indigo-950/25 space-y-1.5">
                    <div className="flex items-center gap-1.5 text-[11px] font-semibold text-indigo-300">
                      <Sparkles className="w-3.5 h-3.5" /> Recommended
                    </div>
                    <div className="text-[11px] font-bold text-white">{suggestion.title}</div>
                    <div className="text-[10px] text-zinc-400 leading-relaxed">
                      {suggestion.reason}
                    </div>
                    <div className="flex gap-1.5 pt-1">
                      <Button
                        size="sm"
                        className="h-7 px-2.5 text-[10px]"
                        onClick={() =>
                          setSettings((prev) => ({
                            ...prev,
                            asrProvider: suggestion.asrProvider,
                            asrModel: suggestion.asrModel,
                            textProvider: suggestion.textProvider,
                            textModel: suggestion.textModel,
                          }))
                        }
                      >
                        Apply
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        className="h-7 px-2.5 text-[10px]"
                        onClick={() =>
                          setSettings((prev) => ({
                            ...prev,
                            asrProvider: "local_whisper",
                            asrModel: suggestion.offlineAltAsrModel,
                            textProvider: suggestion.offlineAltTextProvider,
                            textModel: suggestion.offlineAltTextModel,
                          }))
                        }
                      >
                        All offline
                      </Button>
                    </div>
                  </div>
                )}

                <label className="space-y-1 block">
                  <span className="text-zinc-400 font-medium">Preset</span>
                  <select
                    value={settings.preset}
                    onChange={(e) => applyPreset(e.target.value as ProcessingPreset)}
                    className="w-full rounded-lg bg-zinc-900 border border-zinc-700 px-2.5 py-1.5 text-xs text-white"
                  >
                    <option value="balanced">Balanced</option>
                    <option value="fast">Fast (Greedy decoding)</option>
                    <option value="max_accuracy">Max accuracy (large-v3)</option>
                    <option value="all_offline">All offline</option>
                    <option value="cheapest_cloud">Cheapest cloud (text-only LLM)</option>
                  </select>
                </label>

                <div className="space-y-2 border-t border-zinc-800/80 pt-3">
                  <div className="text-[11px] font-semibold text-zinc-300">Language &amp; Tracks</div>
                  <div className="grid grid-cols-2 gap-2">
                    <label className="space-y-1">
                      <span className="text-[10px] text-zinc-500">Source</span>
                      <select
                        value={settings.sourceLanguage}
                        onChange={(e) => setSettings({ ...settings, sourceLanguage: e.target.value })}
                        className="w-full rounded-lg bg-zinc-900 border border-zinc-700 px-2 py-1.5 text-[11px] text-white"
                      >
                        {languages.map((l) => (
                          <option key={l.code} value={l.code}>
                            {l.name}
                          </option>
                        ))}
                      </select>
                    </label>
                    <label className="space-y-1">
                      <span className="text-[10px] text-zinc-500">Fallback</span>
                      <select
                        value={settings.expectedLanguage}
                        onChange={(e) =>
                          setSettings({ ...settings, expectedLanguage: e.target.value })
                        }
                        className="w-full rounded-lg bg-zinc-900 border border-zinc-700 px-2 py-1.5 text-[11px] text-white"
                      >
                        <option value="hi">Hindi (hi)</option>
                        <option value="en">English (en)</option>
                        <option value="ur">Urdu (ur)</option>
                      </select>
                    </label>
                  </div>

                  <div className="grid grid-cols-2 gap-1.5 pt-1">
                    {(
                      [
                        ["original", "Original"],
                        ["en_simple", "English (simple)"],
                        ["en_faithful", "English (faithful)"],
                        ["hinglish", "Hinglish (Roman)"],
                      ] as const
                    ).map(([id, label]) => (
                      <label key={id} className="flex items-center gap-1.5 text-[11px] text-zinc-300 cursor-pointer">
                        <input
                          type="checkbox"
                          checked={settings.outputTracks.includes(id)}
                          onChange={() => toggleTrack(id)}
                        />
                        {label}
                      </label>
                    ))}
                  </div>

                  <div className="grid grid-cols-2 gap-2 pt-1">
                    <label className="space-y-1">
                      <span className="text-[10px] text-zinc-500">Style</span>
                      <select
                        value={settings.translationStyle}
                        onChange={(e) =>
                          setSettings({
                            ...settings,
                            translationStyle: e.target.value as TranslationStyle,
                          })
                        }
                        className="w-full rounded-lg bg-zinc-900 border border-zinc-700 px-2 py-1 text-[11px] text-white"
                      >
                        <option value="simple">Simple</option>
                        <option value="natural">Natural</option>
                        <option value="literal">Literal</option>
                      </select>
                    </label>
                    <label className="space-y-1">
                      <span className="text-[10px] text-zinc-500">Skip first (sec)</span>
                      <input
                        type="number"
                        min={0}
                        value={settings.skipFirstSec}
                        onChange={(e) =>
                          setSettings({ ...settings, skipFirstSec: Math.max(0, Number(e.target.value) || 0) })
                        }
                        className="w-full rounded-lg bg-zinc-900 border border-zinc-700 px-2 py-1 text-[11px] text-white"
                      />
                    </label>
                  </div>

                  <input
                    type="text"
                    placeholder="Glossary: names, brand terms..."
                    value={settings.glossary}
                    onChange={(e) => setSettings({ ...settings, glossary: e.target.value })}
                    className="w-full rounded-lg bg-zinc-900 border border-zinc-700 px-2.5 py-1.5 text-[11px] text-white"
                  />
                </div>

                <div className="space-y-2 border-t border-zinc-800/80 pt-3">
                  <div className="text-[11px] font-semibold text-zinc-300">Audio Cleanup &amp; Input</div>
                  <label className="flex items-center gap-2 text-[11px] text-zinc-300 cursor-pointer">
                    <input
                      type="checkbox"
                      checked={settings.musicFilter}
                      onChange={(e) => setSettings({ ...settings, musicFilter: e.target.checked })}
                    />
                    Music reduction filter (high/low pass + denoise)
                  </label>
                  <label className="space-y-1 block">
                    <span className="text-[10px] text-zinc-500">VAD Sensitivity</span>
                    <select
                      value={settings.vadSensitivity}
                      onChange={(e) =>
                        setSettings({ ...settings, vadSensitivity: e.target.value as VadSensitivity })
                      }
                      className="w-full rounded-lg bg-zinc-900 border border-zinc-700 px-2 py-1 text-[11px] text-white"
                    >
                      <option value="low">Low (strict — heavy music)</option>
                      <option value="medium">Medium (balanced)</option>
                      <option value="high">High (keep quiet speech)</option>
                    </select>
                  </label>

                  <div className="grid grid-cols-3 gap-1.5">
                    <label className="space-y-0.5">
                      <span className="text-[10px] text-zinc-500">Sort</span>
                      <select
                        value={settings.sortOrder}
                        onChange={(e) =>
                          setSettings({ ...settings, sortOrder: e.target.value as InputSortOrder })
                        }
                        className="w-full rounded-lg bg-zinc-900 border border-zinc-700 px-1.5 py-1 text-[10px] text-white"
                      >
                        <option value="name">Name</option>
                        <option value="date">Date</option>
                        <option value="size">Size</option>
                      </select>
                    </label>
                    <label className="space-y-0.5">
                      <span className="text-[10px] text-zinc-500">From #</span>
                      <input
                        type="number"
                        min={1}
                        value={rangeStart}
                        onChange={(e) => setRangeStart(Math.max(1, Number(e.target.value) || 1))}
                        className="w-full rounded-lg bg-zinc-900 border border-zinc-700 px-1.5 py-1 text-[10px] text-white"
                      />
                    </label>
                    <label className="space-y-0.5">
                      <span className="text-[10px] text-zinc-500">To #</span>
                      <input
                        type="number"
                        min={1}
                        value={rangeEnd}
                        onChange={(e) => setRangeEnd(Math.max(1, Number(e.target.value) || 1))}
                        className="w-full rounded-lg bg-zinc-900 border border-zinc-700 px-1.5 py-1 text-[10px] text-white"
                      />
                    </label>
                  </div>

                  <label className="flex items-center gap-2 text-[11px] text-zinc-300 cursor-pointer">
                    <input
                      type="checkbox"
                      checked={settings.forceReprocess}
                      onChange={(e) =>
                        setSettings({ ...settings, forceReprocess: e.target.checked })
                      }
                    />
                    Force re-process completed files
                  </label>
                  <label className="flex items-center gap-2 text-[11px] text-zinc-400 cursor-pointer">
                    <input
                      type="checkbox"
                      checked={settings.alsoCreateProjects}
                      onChange={(e) =>
                        setSettings({ ...settings, alsoCreateProjects: e.target.checked })
                      }
                    />
                    Also create editor projects
                  </label>
                </div>

                <div className="space-y-2 border-t border-zinc-800/80 pt-3">
                  <div className="text-[11px] font-semibold text-zinc-300">Outputs</div>
                  <div className="grid grid-cols-3 gap-1">
                    {(
                      [
                        ["srt", ".srt"],
                        ["vtt", ".vtt"],
                        ["ass", ".ass"],
                        ["txt_timed", ".txt timed"],
                        ["txt_clean", ".txt clean"],
                        ["json", ".json"],
                      ] as const
                    ).map(([id, label]) => (
                      <label key={id} className="flex items-center gap-1 text-[10px] text-zinc-300 cursor-pointer">
                        <input
                          type="checkbox"
                          checked={settings.formats.includes(id)}
                          onChange={() => toggleFormat(id)}
                        />
                        {label}
                      </label>
                    ))}
                  </div>
                  <div className="grid grid-cols-2 gap-2">
                    <select
                      value={settings.combineMode}
                      onChange={(e) =>
                        setSettings({ ...settings, combineMode: e.target.value as CombineMode })
                      }
                      className="rounded-lg bg-zinc-900 border border-zinc-700 px-2 py-1 text-[11px] text-white"
                    >
                      <option value="separate">One per video</option>
                      <option value="merged">Merged master</option>
                      <option value="both">Both</option>
                    </select>
                    <select
                      value={settings.timestampStyle}
                      onChange={(e) =>
                        setSettings({ ...settings, timestampStyle: e.target.value as TimestampStyle })
                      }
                      className="rounded-lg bg-zinc-900 border border-zinc-700 px-2 py-1 text-[11px] text-white"
                    >
                      <option value="full_ms">HH:MM:SS.mmm</option>
                      <option value="short_mm_ss">[mm:ss]</option>
                      <option value="none">No timestamps</option>
                    </select>
                  </div>
                  <div className="flex gap-1.5">
                    <input
                      type="text"
                      placeholder="Default: <folder>/SubtitleStudio Output"
                      value={settings.outputDir}
                      onChange={(e) => setSettings({ ...settings, outputDir: e.target.value })}
                      className="flex-1 rounded-lg bg-zinc-900 border border-zinc-700 px-2 py-1 text-[10px] text-white font-mono truncate"
                    />
                    <Button size="sm" variant="secondary" className="h-7 px-2" onClick={() => void handlePickOutputDir()}>
                      <FolderOpen className="w-3 h-3" />
                    </Button>
                  </div>
                </div>

                {estimate && (
                  <div className="p-2.5 rounded-xl bg-zinc-900/90 border border-zinc-800 space-y-1 text-[11px]">
                    <div className="flex justify-between text-zinc-300">
                      <span>Est. speech</span>
                      <span className="font-semibold text-white">{estimate.estSpeechMinutes} min</span>
                    </div>
                    <div className="flex justify-between text-zinc-300">
                      <span>Est. ETA / cost</span>
                      <span className="font-semibold text-white">
                        {formatDuration(estimate.estDurationSec * 1000)} &middot; $
                        {estimate.estCostUsd.toFixed(3)}
                      </span>
                    </div>
                    {estimate.notes.map((n, i) => (
                      <div key={i} className="text-[10px] text-amber-300/90 leading-snug">
                        {n}
                      </div>
                    ))}
                  </div>
                )}

                <Button
                  className="w-full"
                  disabled={rangedInputs.length === 0 || isStarting}
                  onClick={() => void handleStartJob()}
                >
                  {isStarting ? (
                    <Loader2 className="w-4 h-4 animate-spin" />
                  ) : (
                    <Play className="w-4 h-4" />
                  )}
                  Start ({rangedInputs.length} file{rangedInputs.length === 1 ? "" : "s"})
                </Button>
              </div>
            )}
          </Card>

          {/* Main Queue Table */}
          <div className="flex-1 min-w-0 space-y-3">
            {/* Pending scanned preview */}
            {scanned.length > 0 && !activeJob && (
              <Card className="p-4 space-y-2.5 bg-zinc-950/90 border-zinc-800">
                <div className="flex items-center justify-between text-xs">
                  <span className="font-semibold text-white">
                    Staged {rangedInputs.length} of {scanned.length} video
                    {scanned.length === 1 ? "" : "s"} ({formatSize(totalSelectedBytes)})
                  </span>
                  <Button size="sm" variant="ghost" onClick={() => setScanned([])}>
                    Clear
                  </Button>
                </div>
                <div className="max-h-72 overflow-y-auto divide-y divide-zinc-800/80 border border-zinc-800 rounded-xl">
                  {rangedInputs.map((f, idx) => (
                    <div key={f.filePath} className="px-3 py-2 flex items-center justify-between text-xs">
                      <div className="min-w-0 flex items-center gap-2">
                        <span className="font-mono text-[10px] text-zinc-500 w-6">#{idx + rangeStart}</span>
                        <span className="text-zinc-200 truncate">{f.filename}</span>
                      </div>
                      <div className="flex items-center gap-2 shrink-0">
                        {f.alreadyDone && <Badge variant="success">Done before</Badge>}
                        <span className="font-mono text-[10px] text-zinc-500">
                          {formatSize(f.sizeBytes)}
                        </span>
                      </div>
                    </div>
                  ))}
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
