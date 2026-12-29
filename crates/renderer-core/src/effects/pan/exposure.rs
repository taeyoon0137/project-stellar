//! Keep newly revealed geometry in its original pose. Maintain a sorted
//! index of the appended ranges and compact the geometry only when it has
//! become too fragmented. Coverage is additive and never needs reordering.

use super::super::abi::{BAND_VERTICES, CANVAS_BAND_STRIDE};
use super::{Arc, Masks, SceneNode};

struct Span {
    z: stellar_scene::ZOrder,
    node: Arc<SceneNode>,
    fixed: usize,
    start: u32,
    end: u32,
}

pub(super) struct Exposure {
    pub masks: Masks,
    spans: Vec<Span>,
    added: Vec<Span>,
    scratch: Vec<u8>,
    cursor: usize,
    vertices: u32,
    compact: bool,
}

impl Exposure {
    pub(super) fn new(masks: Masks) -> Self {
        Self {
            masks,
            spans: Vec::new(),
            added: Vec::new(),
            scratch: Vec::new(),
            cursor: 0,
            vertices: 0,
            compact: false,
        }
    }

    /// The walk and the span index are both in paint order.
    pub(super) fn lookup(
        &mut self,
        node: &Arc<SceneNode>,
        fixed: usize,
    ) -> Option<Option<(u32, u32)>> {
        let z = node.z();
        while let Some(span) = self.spans.get(self.cursor) {
            if span.z > z {
                break;
            }
            self.cursor += 1;
            if span.z == z {
                if !Arc::ptr_eq(&span.node, node) || span.fixed != fixed {
                    return None;
                }
                return Some(Some((span.start, span.end)));
            }
        }
        Some(None)
    }

    pub(super) fn add(
        &mut self,
        node: &Arc<SceneNode>,
        fixed: usize,
        count: u32,
    ) -> Option<(u32, u32)> {
        // Limit retained node references even for zero-area primitives.
        if self.spans.len() + self.added.len() >= 32_768 {
            return None;
        }
        let start = self.vertices;
        let end = start.checked_add(count)?;
        self.vertices = end;
        self.added.push(Span {
            z: node.z(),
            node: Arc::clone(node),
            fixed,
            start,
            end,
        });
        Some((start, end))
    }

    pub(super) fn finish(&mut self) {
        self.cursor = 0;
        if self.added.is_empty() {
            return;
        }
        self.spans.append(&mut self.added);
        // Each half is already in paint order. A stable sort can merge
        // those two runs directly, without following the scene pointers.
        self.spans.sort_by_key(|span| span.z);
        // Repacking rewrites the entire band buffer. For larger streams
        // allow more draws while each still covers a long span of bands.
        let bands = (self.vertices / BAND_VERTICES) as usize;
        let limit = (bands / 256).clamp(256, 512);
        self.compact = self
            .spans
            .windows(2)
            .filter(|pair| pair[0].end != pair[1].start)
            .nth(limit)
            .is_some();
    }

    /// Each band references its own style by a relative distance.
    pub(super) fn compact(&mut self, bands: &mut Vec<u8>) -> Option<bool> {
        if !std::mem::take(&mut self.compact) {
            return Some(false);
        }
        {
            self.scratch.clear();
            self.scratch.reserve(bands.len());
            let byte =
                |vertex: u32| (vertex / BAND_VERTICES) as usize * CANVAS_BAND_STRIDE as usize;
            // Most spans are already consecutive. Copy each run once,
            // then keep using its original relative style addresses.
            let (mut first, mut end, mut next) = (0, 0, 0);
            for span in &mut self.spans {
                if span.start != end {
                    self.scratch
                        .extend_from_slice(bands.get(byte(first)..byte(end))?);
                    first = span.start;
                }
                end = span.end;
                let length = end - span.start;
                span.start = next;
                next += length;
                span.end = next;
            }
            self.scratch
                .extend_from_slice(bands.get(byte(first)..byte(end))?);
            std::mem::swap(bands, &mut self.scratch);
        }
        Some(true)
    }
}
