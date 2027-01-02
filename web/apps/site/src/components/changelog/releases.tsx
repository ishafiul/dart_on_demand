/** Every release on the changelog, newest first. */
import type { ComponentType } from "react"

import { Release050 } from "@/components/changelog/v0-5-0"
import { Release060 } from "@/components/changelog/v0-6-0"
import { Release061 } from "@/components/changelog/v0-6-1"
import { Release062 } from "@/components/changelog/v0-6-2"
import { Release070 } from "@/components/changelog/v0-7-0"
import { Release071 } from "@/components/changelog/v0-7-1"
import { Release080 } from "@/components/changelog/v0-8-0"
import { Release081 } from "@/components/changelog/v0-8-1"
import { Release082 } from "@/components/changelog/v0-8-2"
import { Release090 } from "@/components/changelog/v0-9-0"
import { Release091 } from "@/components/changelog/v0-9-1"
import { Release0100 } from "@/components/changelog/v0-10-0"

export type Release = {
  version: string
  date: string
  summary: string
  Notes: ComponentType
}

export const releases: Array<Release> = [
  {
    version: "0.10.0",
    date: "January 1, 2027",
    summary:
      "Connect an app to a GitHub repository, and every push deploys it, with no token to store.",
    Notes: Release0100,
  },
  {
    version: "0.9.1",
    date: "January 1, 2027",
    summary: "A small fix: an update from the console now ends by itself.",
    Notes: Release091,
  },
  {
    version: "0.9.0",
    date: "January 1, 2027",
    summary:
      "Your machines connect to each other by themselves and share visitors' requests, with no load balancer of your own.",
    Notes: Release090,
  },
  {
    version: "0.8.2",
    date: "January 1, 2027",
    summary:
      "New dod commands to start, check and restart apps, cron jobs in your own time zone, and security fixes.",
    Notes: Release082,
  },
  {
    version: "0.8.1",
    date: "December 31, 2026",
    summary: "An app's numbers in the console now stay through an update.",
    Notes: Release081,
  },
  {
    version: "0.8.0",
    date: "December 31, 2026",
    summary:
      "AI assistants can deploy and manage your apps, and the console is easier to use.",
    Notes: Release080,
  },
  {
    version: "0.7.1",
    date: "December 31, 2026",
    summary:
      "A security release with 4 fixes, and steadier durable objects, alarms and secrets.",
    Notes: Release071,
  },
  {
    version: "0.7.0",
    date: "December 25, 2026",
    summary:
      "Previews, your own domains, logs and alerts, backups and takeover, controls for cron jobs, queues and KV, safer accounts, and fair limits on a shared server.",
    Notes: Release070,
  },
  {
    version: "0.6.2",
    date: "December 25, 2026",
    summary:
      "Team invitations need your yes, a new permission for stored data and logs, and 9 security fixes.",
    Notes: Release062,
  },
  {
    version: "0.6.1",
    date: "December 25, 2026",
    summary: "A security release with 5 fixes, 2 of them critical. Update now.",
    Notes: Release061,
  },
  {
    version: "0.6.0",
    date: "December 24, 2026",
    summary:
      "A team switcher in the console, joining machines over HTTPS, and 12 security fixes.",
    Notes: Release060,
  },
  {
    version: "0.5.0",
    date: "December 24, 2026",
    summary:
      "Cron jobs, queues, Serverpod future calls that wake a sleeping app, and headers and redirects for static sites.",
    Notes: Release050,
  },
]
