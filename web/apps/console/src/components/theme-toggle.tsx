import { Moon, Sun } from "lucide-react"
import { Button } from "@workspace/ui/components/button"

/**
 * Runs before the page paints (see __root.tsx): applies the stored choice,
 * or the system's, and follows the system while nothing is stored.
 */
export const themeScript = `(function(){try{var q=matchMedia('(prefers-color-scheme: dark)'),r=document.documentElement,t=localStorage.getItem('theme');r.classList.toggle('dark',t?t==='dark':q.matches);q.addEventListener('change',function(e){if(!localStorage.getItem('theme'))r.classList.toggle('dark',e.matches)})}catch(e){}})()`

/**
 * Two states: follow the system, or the opposite of what's on screen. Going
 * back to match the system forgets the choice, so the page follows the
 * system again.
 */
function toggleTheme() {
  const root = document.documentElement
  const system = matchMedia("(prefers-color-scheme: dark)").matches
    ? "dark"
    : "light"
  const next = root.classList.contains("dark") ? "light" : "dark"
  try {
    if (next === system) localStorage.removeItem("theme")
    else localStorage.setItem("theme", next)
  } catch {
    // Storage blocked: the switch still works for this page.
  }
  root.classList.toggle("dark", next === "dark")
}

export function ThemeToggle() {
  return (
    <Button variant="ghost" size="icon" onClick={toggleTheme}>
      <Moon className="dark:hidden" />
      <Sun className="hidden dark:block" />
      <span className="sr-only dark:hidden">Switch to dark theme</span>
      <span className="sr-only hidden dark:inline">Switch to light theme</span>
    </Button>
  )
}
