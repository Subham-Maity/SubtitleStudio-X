import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Info, Star, X } from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import { getAiCatalog } from "@/lib/tauri";
import { Badge, Card } from "@/components/ui/card";

interface ProviderComparePopoverProps {
  label?: string;
}

export function ProviderComparePopover({ label = "Compare providers" }: ProviderComparePopoverProps) {
  const [open, setOpen] = useState(false);

  const { data: catalog = [] } = useQuery({
    queryKey: ["ai-catalog"],
    queryFn: getAiCatalog,
    enabled: open,
  });

  const asrRows = catalog.filter((c) => c.slot === "asr");
  const textRows = catalog.filter((c) => c.slot === "text");

  const renderStars = (count: number) => (
    <span className="inline-flex items-center gap-0.5 text-amber-400" aria-label={`${count} of 5`}>
      {Array.from({ length: 5 }).map((_, idx) => (
        <Star
          key={idx}
          className={`w-3 h-3 ${idx < count ? "fill-amber-400 text-amber-400" : "text-zinc-700"}`}
        />
      ))}
    </span>
  );

  return (
    <>
      <button
        type="button"
        onClick={() => setOpen(true)}
        className="inline-flex items-center gap-1 rounded-full border border-zinc-700 bg-zinc-900/90 px-2 py-0.5 text-[10px] font-medium text-zinc-300 hover:text-white hover:border-indigo-500/60 transition-colors cursor-pointer"
        title={label}
      >
        <Info className="w-3 h-3 text-indigo-400" />
        <span>i</span>
      </button>

      <AnimatePresence>
        {open && (
          <motion.div
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            className="fixed inset-0 z-50 bg-black/75 backdrop-blur-sm flex items-center justify-center p-4"
            onClick={() => setOpen(false)}
          >
            <motion.div
              initial={{ opacity: 0, scale: 0.96, y: 8 }}
              animate={{ opacity: 1, scale: 1, y: 0 }}
              exit={{ opacity: 0, scale: 0.96, y: 6 }}
              transition={{ duration: 0.16 }}
              className="w-full max-w-4xl max-h-[85vh] overflow-y-auto"
              onClick={(e) => e.stopPropagation()}
            >
              <Card className="p-5 bg-zinc-950/95 border-zinc-800 space-y-5 relative">
                <button
                  type="button"
                  onClick={() => setOpen(false)}
                  aria-label="Close comparison"
                  className="absolute top-4 right-4 p-1.5 rounded-lg text-zinc-400 hover:text-white hover:bg-zinc-800 cursor-pointer"
                >
                  <X className="w-4 h-4" />
                </button>

                <div>
                  <h3 className="text-base font-bold text-white">
                    Local &amp; Cloud Provider Comparison
                  </h3>
                  <p className="text-xs text-zinc-400 mt-0.5">
                    Approximate figures loaded from <code className="font-mono text-zinc-300">ai/catalog.json</code>.
                    Always verify pricing directly with your cloud provider.
                  </p>
                </div>

                {[
                  { title: "Speech → Text (ASR)", rows: asrRows },
                  { title: "Text → Text (Translate / Transliterate)", rows: textRows },
                ].map((group) => (
                  <div key={group.title} className="space-y-2">
                    <h4 className="text-xs font-semibold uppercase tracking-wider text-indigo-300">
                      {group.title}
                    </h4>
                    <div className="overflow-x-auto border border-zinc-800 rounded-xl">
                      <table className="w-full text-left text-[11px]">
                        <thead className="bg-zinc-900/90 text-zinc-400 border-b border-zinc-800">
                          <tr>
                            <th className="py-2 px-3 font-medium">Option</th>
                            <th className="py-2 px-3 font-medium">Hindi / Hinglish</th>
                            <th className="py-2 px-3 font-medium">Speed (1 h)</th>
                            <th className="py-2 px-3 font-medium">Cost / 1 h</th>
                            <th className="py-2 px-3 font-medium">Privacy</th>
                            <th className="py-2 px-3 font-medium">Needs</th>
                          </tr>
                        </thead>
                        <tbody className="divide-y divide-zinc-800/80">
                          {group.rows.map((r) => (
                            <tr key={r.id} className="hover:bg-zinc-900/40">
                              <td className="py-2 px-3">
                                <div className="font-semibold text-white">{r.label}</div>
                                <div className="text-[10px] text-zinc-500">{r.notes}</div>
                              </td>
                              <td className="py-2 px-3">{renderStars(r.hindiAccuracy)}</td>
                              <td className="py-2 px-3 text-zinc-300">{r.speedLabel}</td>
                              <td className="py-2 px-3 text-zinc-200">{r.costPerHourLabel}</td>
                              <td className="py-2 px-3">
                                <Badge variant={r.isCloud ? "warning" : "success"}>
                                  {r.privacy}
                                </Badge>
                              </td>
                              <td className="py-2 px-3 text-zinc-400">{r.requires}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                  </div>
                ))}
              </Card>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>
    </>
  );
}

