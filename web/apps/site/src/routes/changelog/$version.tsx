import { createFileRoute, notFound } from "@tanstack/react-router"

import { releases } from "@/components/changelog/releases"
import { PageTitle } from "@/components/docs/prose"

export const Route = createFileRoute("/changelog/$version")({
  loader: ({ params }) => {
    const release = releases.find((r) => r.version === params.version)
    if (!release) throw notFound()
    return { version: release.version }
  },
  head: ({ params }) => ({
    meta: [{ title: `Dart on Demand ${params.version} · Changelog` }],
  }),
  component: ReleasePage,
})

function ReleasePage() {
  const { version } = Route.useLoaderData()
  const release = releases.find((r) => r.version === version)
  if (!release) return null
  const { Notes } = release
  return (
    <>
      <PageTitle
        lead={
          <>
            <time>{release.date}</time>
            <span aria-hidden="true"> · </span>
            {release.summary}
          </>
        }
      >
        Dart on Demand {release.version}
      </PageTitle>
      <Notes />
    </>
  )
}
