import { Link } from "@tanstack/react-router"
import { useGetBackups } from "@workspace/api/endpoints/backups"
import {
  Alert,
  AlertDescription,
  AlertTitle,
} from "@workspace/ui/components/alert"
import { CircleAlert } from "lucide-react"

import { ago } from "@/lib/format"

/**
 * On every page, for admins: backups are late, or nobody could open one. On
 * the Backups page itself with what to do, elsewhere with the way there.
 */
export function BackupAlert({ here = false }: { here?: boolean }) {
  const { data } = useGetBackups({
    query: { refetchInterval: 10 * 60_000, retry: false },
  })
  if (!data || (!data.late && data.key_saved)) return null
  const link = !here && (
    <p>
      <Link to="/console/backups" className="underline underline-offset-4">
        Go to Backups
      </Link>
    </p>
  )
  return data.late ? (
    <Alert variant="destructive">
      <CircleAlert />
      <AlertTitle>No recent backup of this server</AlertTitle>
      <AlertDescription>
        <p>
          {data.last_at
            ? `The last one was made ${ago(data.last_at)}.`
            : "None has worked so far."}{" "}
          If the server is lost, so are newer accounts, domains and app
          secrets.
        </p>
        {link}
      </AlertDescription>
    </Alert>
  ) : (
    <Alert>
      <CircleAlert />
      <AlertTitle>Save the recovery key for your backups</AlertTitle>
      <AlertDescription>
        <p>
          Backups are encrypted, and the key is only on the server. If the
          server is lost, nobody can open them. Print it there with{" "}
          <code className="font-mono">sudo dod-server backup key</code> and keep
          it somewhere else: this message goes once it has been printed.
        </p>
        {link}
      </AlertDescription>
    </Alert>
  )
}
