import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AnimatePresence, motion } from "motion/react";
import { Check, Loader2, Pencil, X } from "lucide-react";
import { toast } from "sonner";
import {
  formatTauriError,
  getJobItemSegments,
  localFileAssetUrl,
  updateJobSegment,
} from "@/lib/tauri";
import type { JobItem, JobSegment } from "@/types/studio";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/card";

interface JobPreviewDrawerProps {
  item: JobItem | null;
  onClose: () => void;
}

type TrackKey = "orig" | "en" | "en-faithful" | "hi-roman";

function formatMmSs(ms: number): string {
  const sec = Math.max(0, Math.floor(ms / 1000));
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

function textForTrack(seg: JobSegment, track: TrackKey): string {
  switch (track) {
    case "en":
      return seg.enText ?? seg.origText;
    case "en-faithful":
      return seg.enFaithfulText ?? seg.enText ?? seg.origText;
    case "hi-roman":
      return seg.hinglishText ?? seg.origText;
    default:
      return seg.origText;
  }
}

export function JobPreviewDrawer({ item, onClose }: JobPreviewDrawerProps) {
  const queryClient = useQueryClient();
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const [currentMs, setCurrentMs] = useState(0);
  const [track, setTrack] = useState<TrackKey>("en");
  const [editingId, setEditingId] = useState<string | null>(null);
  const [draftText, setDraftText] = useState("");
  const [saving, setSaving] = useState(false);

  const { data: segments = [], isLoading } = useQuery({
    queryKey: ["job-item-segments", item?.id],
    queryFn: () => getJobItemSegments(item ? item.id : ""),
    enabled: Boolean(item),
  });

  useEffect(() => {
    setCurrentMs(0);
    setEditingId(null);
    if (!item) return;
    if (segments.some((s) => Boolean(s.enText))) {
      setTrack("en");
    } else if (segments.some((s) => Boolean(s.hinglishText))) {
      setTrack("hi-roman");
    } else {
      setTrack("orig");
    }
  }, [item, segments]);

  const activeCue = useMemo(() => {
    return segments.find((s) => currentMs >= s.startMs && currentMs <= s.endMs) ?? null;
  }, [segments, currentMs]);

  const handleSeek = (ms: number) => {
    if (videoRef.current) {
      videoRef.current.currentTime = Math.max(0, ms / 1000);
      setCurrentMs(ms);
    }
  };

  const handleSaveEdit = async (seg: JobSegment) => {
    setSaving(true);
    try {
      await updateJobSegment(seg.id, track, draftText.trim());
      setEditingId(null);
      await queryClient.invalidateQueries({ queryKey: ["job-item-segments", item?.id] });
      toast.success("Segment updated — use Re-export to refresh files");
    } catch (err) {
      toast.error(formatTauriError(err));
    } finally {
      setSaving(false);
    }
  };

  const availableTracks: Array<{ id: TrackKey; label: string }> = [
    { id: "orig", label: "Original" },
    ...(segments.some((s) => Boolean(s.enText)) ? [{ id: "en" as const, label: "English" }] : []),
    ...(segments.some((s) => Boolean(s.enFaithfulText))
      ? [{ id: "en-faithful" as const, label: "English (Faithful)" }]
      : []),
    ...(segments.some((s) => Boolean(s.hinglishText))
      ? [{ id: "hi-roman" as const, label: "Hinglish" }]
      : []),
  ];

  return (
    <AnimatePresence>
      {item && (
        <motion.div
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          className="fixed inset-0 z-50 bg-black/65 backdrop-blur-sm flex justify-end"
          onClick={onClose}
        >
          <motion.aside
            initial={{ x: 480, opacity: 0.6 }}
            animate={{ x: 0, opacity: 1 }}
            exit={{ x: 480, opacity: 0 }}
            transition={{ type: "spring", stiffness: 320, damping: 32 }}
            className="w-full max-w-2xl h-full bg-zinc-950 border-l border-zinc-800 flex flex-col shadow-2xl"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="px-5 py-3.5 border-b border-zinc-800 flex items-center justify-between gap-3">
              <div className="min-w-0">
                <h3 className="text-sm font-bold text-white truncate">{item.filename}</h3>
                <div className="flex items-center gap-2 mt-0.5 text-[11px] text-zinc-400">
                  {item.detectedLanguage && (
                    <Badge variant="default">
                      {item.detectedLanguage.toUpperCase()}
                      {item.langConfidence !== null
                        ? ` ${Math.round(item.langConfidence * 100)}%`
                        : ""}
                    </Badge>
                  )}
                  {item.modelUsed && <span className="font-mono">{item.modelUsed}</span>}
                </div>
              </div>
              <Button variant="ghost" size="icon" onClick={onClose} aria-label="Close preview">
                <X className="w-4 h-4" />
              </Button>
            </div>

            <div className="relative bg-black border-b border-zinc-800 aspect-video shrink-0">
              <video
                ref={videoRef}
                src={localFileAssetUrl(item.filePath)}
                controls
                onTimeUpdate={(e) => setCurrentMs(Math.round(e.currentTarget.currentTime * 1000))}
                className="w-full h-full object-contain"
              />
              {activeCue && (
                <div className="pointer-events-none absolute inset-x-6 bottom-12 flex justify-center">
                  <div className="max-w-[90%] rounded-lg bg-black/75 px-3.5 py-1.5 text-center text-sm font-semibold text-white shadow-lg">
                    {textForTrack(activeCue, track)}
                  </div>
                </div>
              )}
            </div>

            <div className="px-5 py-2.5 border-b border-zinc-800 flex items-center gap-1.5 flex-wrap">
              <span className="text-[11px] text-zinc-500 mr-1">Track:</span>
              {availableTracks.map((t) => (
                <button
                  key={t.id}
                  type="button"
                  onClick={() => setTrack(t.id)}
                  className={`rounded-lg px-2.5 py-1 text-[11px] font-semibold transition-colors cursor-pointer ${
                    track === t.id
                      ? "bg-indigo-600 text-white"
                      : "bg-zinc-900 text-zinc-400 hover:text-white border border-zinc-800"
                  }`}
                >
                  {t.label}
                </button>
              ))}
            </div>

            <div className="flex-1 overflow-y-auto p-4 space-y-2">
              {isLoading ? (
                <div className="py-12 flex items-center justify-center gap-2 text-xs text-zinc-400">
                  <Loader2 className="w-4 h-4 animate-spin text-indigo-400" />
                  Loading segments...
                </div>
              ) : segments.length === 0 ? (
                <div className="py-12 text-center text-xs text-zinc-500">
                  No transcript segments stored for this item yet.
                </div>
              ) : (
                segments.map((seg) => {
                  const isActive = activeCue?.id === seg.id;
                  const isEditing = editingId === seg.id;
                  const text = textForTrack(seg, track);
                  return (
                    <div
                      key={seg.id}
                      className={`p-3 rounded-xl border transition-colors ${
                        isActive
                          ? "bg-indigo-950/35 border-indigo-500/50"
                          : "bg-zinc-900/50 border-zinc-800 hover:border-zinc-700"
                      }`}
                    >
                      <div className="flex items-start justify-between gap-2">
                        <button
                          type="button"
                          onClick={() => handleSeek(seg.startMs)}
                          className="font-mono text-[10px] text-indigo-400 hover:text-indigo-300 shrink-0 mt-0.5 cursor-pointer"
                        >
                          {formatMmSs(seg.startMs)}
                        </button>

                        {isEditing ? (
                          <div className="flex-1 space-y-2">
                            <textarea
                              value={draftText}
                              onChange={(e) => setDraftText(e.target.value)}
                              rows={2}
                              className="w-full rounded-lg bg-zinc-950 border border-zinc-700 px-2.5 py-1.5 text-xs text-white focus:outline-none focus:ring-1 focus:ring-indigo-500"
                            />
                            <div className="flex gap-1.5 justify-end">
                              <Button
                                size="sm"
                                variant="ghost"
                                onClick={() => setEditingId(null)}
                              >
                                Cancel
                              </Button>
                              <Button
                                size="sm"
                                disabled={saving}
                                onClick={() => void handleSaveEdit(seg)}
                              >
                                <Check className="w-3 h-3" /> Save
                              </Button>
                            </div>
                          </div>
                        ) : (
                          <button
                            type="button"
                            onClick={() => handleSeek(seg.startMs)}
                            className="flex-1 text-left text-xs text-zinc-200 leading-relaxed cursor-pointer"
                          >
                            {text}
                          </button>
                        )}

                        {!isEditing && (
                          <button
                            type="button"
                            onClick={() => {
                              setEditingId(seg.id);
                              setDraftText(text);
                            }}
                            className="p-1 rounded-md text-zinc-500 hover:text-white hover:bg-zinc-800 cursor-pointer shrink-0"
                            title="Edit line"
                          >
                            <Pencil className="w-3 h-3" />
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })
              )}
            </div>
          </motion.aside>
        </motion.div>
      )}
    </AnimatePresence>
  );
}

