/** Only traverse the currently authorized projection. Reverse steps retain
 * the direction of the original predicate. Structural folders and tags are
 * useful for navigation but cannot establish a connection between findings. */
interface Link {
  source_id: string;
  target_id: string;
  kind: string;
  label?: string;
  confidence?: string;
  unresolved: boolean;
}
export interface EvidenceStep {
  id: string;
  relation: string;
  reverse: boolean;
  confidence?: string;
}
export interface EvidenceTrail {
  steps: EvidenceStep[];
  limited: boolean;
}
export function evidencePath(
  snapshot: { nodes: readonly { id: string; kind: string }[]; edges: readonly Link[] },
  from: string, to: string, maxHops = 6,
): EvidenceTrail {
  const ids = new Set(snapshot.nodes.filter((n) =>
    !["bundle", "directory", "tag", "community"].includes(n.kind)).map((n) => n.id));
  if (!ids.has(from) || !ids.has(to)) return { steps: [], limited: false };
  const links = new Map<string, EvidenceStep[]>();
  const edgeLimit = 20_000;
  let limited = snapshot.edges.length > edgeLimit;
  for (const link of snapshot.edges.slice(0, edgeLimit)) {
    if (link.unresolved || !ids.has(link.source_id) || !ids.has(link.target_id)
      || ["scoped_to", "tagged_with"].includes(link.kind)) continue;
    for (const reverse of [false, true]) {
      const key = reverse ? link.target_id : link.source_id;
      const bucket = links.get(key) ?? [];
      bucket.push({ id: reverse ? link.source_id : link.target_id,
        relation: link.label || link.kind.replaceAll("_", " "), reverse, confidence: link.confidence });
      links.set(key, bucket);
    }
  }
  const queue: EvidenceStep[][] = [[{ id: from, relation: "Start", reverse: false }]];
  const seen = new Set([from]);
  for (let i = 0; i < queue.length; ++i) {
    const path = queue[i]!;
    const id = path[path.length - 1]!.id;
    if (id === to) return { steps: path, limited };
    const next = links.get(id) ?? [];
    if (path.length > Math.min(maxHops, 6)) {
      if (next.some((step) => !seen.has(step.id))) limited = true;
      continue;
    }
    for (const step of next.sort((a, b) => a.id.localeCompare(b.id) || a.relation.localeCompare(b.relation))) {
      if (seen.has(step.id)) continue;
      if (seen.size >= 1_000) { limited = true; break; }
      seen.add(step.id);
      queue.push([...path, step]);
    }
  }
  return { steps: [], limited };
}
