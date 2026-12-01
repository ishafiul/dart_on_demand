/** Building blocks for docs pages: headings, paragraphs, code, notes. */
import type { ReactNode } from "react"
import { Terminal } from "@workspace/ui/components/terminal"

export function PageTitle({ children, lead }: { children: ReactNode; lead: ReactNode }) {
  return (
    <header className="mb-10">
      <h1 className="font-heading text-4xl font-semibold tracking-tight text-balance">{children}</h1>
      <p className="mt-3 text-lg text-pretty text-muted-foreground">{lead}</p>
    </header>
  )
}

/** A section heading people can link to (`#id`). */
export function H2({ id, children }: { id: string; children: ReactNode }) {
  return (
    <h2 id={id} className="mt-14 mb-3 scroll-mt-24 font-heading text-2xl font-semibold tracking-tight">
      <a href={`#${id}`} className="hover:underline hover:underline-offset-4">
        {children}
      </a>
    </h2>
  )
}

export function H3({ children }: { children: ReactNode }) {
  return <h3 className="mt-8 mb-2 font-heading text-lg font-semibold">{children}</h3>
}

export function P({ children }: { children: ReactNode }) {
  return <p className="my-4 leading-7 text-pretty">{children}</p>
}

export function List({ children, ordered = false }: { children: ReactNode; ordered?: boolean }) {
  const cls = "my-4 flex flex-col gap-2 pl-6 leading-7"
  return ordered ? (
    <ol className={`${cls} list-decimal`}>{children}</ol>
  ) : (
    <ul className={`${cls} list-disc`}>{children}</ul>
  )
}

/** Code inside a sentence. */
export function C({ children }: { children: ReactNode }) {
  return <code className="rounded-md bg-muted px-1.5 py-0.5 font-mono text-sm">{children}</code>
}

/** A block of code or a file. */
export function Code({ children }: { children: string }) {
  return (
    <Terminal size="auto" className="my-5 overflow-x-auto">
      <pre>{children.trim()}</pre>
    </Terminal>
  )
}

/** Something worth stopping for. */
export function Note({ title, children }: { title: string; children: ReactNode }) {
  return (
    <aside className="my-6 rounded-xl border bg-muted p-5">
      <p className="font-semibold">{title}</p>
      <div className="mt-1 leading-7 text-muted-foreground">{children}</div>
    </aside>
  )
}

/** Plain words on the left, what the code and README call it on the right. */
export function Glossary({ items }: { items: Array<[string, ReactNode, string]> }) {
  return (
    <dl className="my-6 divide-y rounded-xl border">
      {items.map(([word, meaning, tech]) => (
        <div key={word} className="grid gap-1 p-4 sm:grid-cols-4 sm:gap-4">
          <dt className="font-semibold">{word}</dt>
          <dd className="leading-6 text-muted-foreground sm:col-span-2">{meaning}</dd>
          <dd className="font-mono text-sm text-muted-foreground">{tech}</dd>
        </div>
      ))}
    </dl>
  )
}
