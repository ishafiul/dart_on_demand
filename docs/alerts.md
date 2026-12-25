# Alerts

The deploy service looks for problems every half minute, and tells people when one starts and when it is over:

| Problem | When | Who is told |
|---|---|---|
| A node is offline | it didn't report for 3 minutes | admins |
| An app keeps crashing | it crashed or didn't start more than twice [in a row](apps.md#when-an-app-crashes) | the team's owners |
| An app answers with errors | at least 20 requests, and one in ten, got a 5xx in the last 5 minutes | the team's owners |
| A limit is reached | the team's quota for stored data or KV writes, or the app's KV writes or queue messages of this month | the team's owners |
| HTTPS has a problem | the console's domain or an app's own has no valid certificate, or one that ends within a week and wasn't renewed | admins, or the team's owners |
| There is no fresh backup | the latest daily [backup](install.md#backups) failed, or is over two days old | admins |

The console's **Alerts** page shows the problems of now and of the last 30 days, and is where owners and admins say how they are told.

A problem is over once it wasn't seen for ten minutes, so one that comes and goes isn't told each time. Restarting the deploy service neither repeats alerts nor forgets them. Deleting an app or a node ends its alerts without a message.

The service that looks is the deploy service itself: **if its own machine is down, nobody is told**. Watch that one from outside, for example with an uptime check on `https://<console domain>/health`.

## Email

On from the start when the server [sends email](accounts.md#email), and turned off per team, or for the server, on the Alerts page. Admins' emails go to `API_NOTIFY_EMAIL` if that's set, else to every admin.

## Webhooks

Each team can have 5, and so can the server. Add the address on the Alerts page, then **Send a test**. The address is encrypted with the server's secrets key and never shown again: who has it can post there.

- **Slack:** an [incoming webhook](https://api.slack.com/messaging/webhooks) (`https://hooks.slack.com/services/...`).
- **Discord:** a channel's webhook, under Edit channel, Integrations (`https://discord.com/api/webhooks/...`).
- **Any other address** gets a `POST` with JSON, and must answer with a 2xx within 10 seconds:

```json
{
  "text": "shop keeps crashing\nIt crashed or didn't start 3 times in a row, ...",
  "server": "https://deploy.example.com",
  "alerts": [
    {
      "event": "started",
      "id": 12,
      "kind": "crash",
      "title": "shop keeps crashing",
      "detail": "It crashed or didn't start 3 times in a row, ...",
      "team": "acme",
      "app": "shop-k3f9x2",
      "started_at": "2026-05-04T09:12:30Z",
      "seen_at": "2026-05-04T09:12:30Z",
      "ended_at": null
    }
  ]
}
```

`event` is `started` or `over`; `kind` is `node`, `crash`, `errors`, `limit`, `https` or `backup`; `team` is null for the server's. A test has no `alerts`.

A message that doesn't arrive is sent again after 20 seconds and after 2 more minutes, so the same one can come twice: `id` and `event` tell. The page shows why the last one didn't arrive.

A team's webhook must be `https://` and lead to a public address, so nobody can use the server to reach its own network. Admins' webhooks for the server can be any address, also a private one. Redirects aren't followed.
