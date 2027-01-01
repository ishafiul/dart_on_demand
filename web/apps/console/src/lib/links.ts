import type { NodeDto } from "@workspace/api/model"

type Node = Pick<NodeDto, "name" | "link_problem"> & {
  live?: Pick<NonNullable<NodeDto["live"]>, "online" | "link"> | null
}

/**
 * Whether a machine reaches the others: what's wrong, or a note when nothing
 * is. Undefined when there's nothing to say, such as with one machine.
 */
export function linkState(
  node: Node,
  nodes: Node[]
): { problems: string[]; note: string } | undefined {
  const others = nodes.filter((n) => n.name !== node.name && n.live?.online)
  const link = node.live?.link
  if (!node.live?.online || !link || others.length === 0) return undefined
  if (link.by_hand)
    return { problems: [], note: "Connected by hand, over plain HTTP" }
  const own = [node.link_problem, link.problem].filter((p) => p != null)
  // One that's off is shown as offline already.
  const unreached = link.peers
    .filter((p) => !p.ok && others.some((n) => n.name === p.name))
    .map((p) => `Can't reach ${p.name}: ${p.error ?? "no answer"}`)
  const reached = link.peers.filter(
    (p) => p.ok && others.some((n) => n.name === p.name)
  )
  return {
    problems: [...own, ...unreached],
    note:
      reached.length === others.length
        ? "Reaches the other machines"
        : `Reaches ${reached.length} of ${others.length} other machines`,
  }
}
