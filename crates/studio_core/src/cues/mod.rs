//! Subtitle cue generation and SRT/TXT export utilities.

pub mod exporter;
pub mod generator;
pub mod segmenter;
pub mod writers;

pub use exporter::{export_project_subtitles, format_ms_to_srt_time, merge_project_subtitles};
pub use generator::{GeneratedCue, generate_cues};
pub use segmenter::{SegmentedCue, SegmenterOptions, segment_transcript, split_sentences, wrap_lines};
pub use writers::{
    JobOutputFormat, ManifestEntry, OutputManifest, TimestampStyle, WritableCue, WritableItem,
    compute_collision_safe_stems, format_ass_ms, format_output_filename, format_short_mm_ss,
    format_srt_ms, format_vtt_ms, read_manifest, render_merged, render_single, write_manifest,
};

