import { useId, useState } from "react"
import { Button } from "@workspace/ui/components/button"
import { Field, FieldDescription, FieldLabel } from "@workspace/ui/components/field"
import { Input } from "@workspace/ui/components/input"

/**
 * The code for two-step sign-in, as the form field `code`: from the
 * authenticator app, or a recovery code when `recovery` allows one.
 */
export function CodeField({
  recovery = true,
  autoFocus = false,
}: {
  recovery?: boolean
  autoFocus?: boolean
}) {
  const id = useId()
  const [other, setOther] = useState(false)
  return (
    <Field>
      <FieldLabel htmlFor={id}>{other ? "Recovery code" : "Code"}</FieldLabel>
      <FieldDescription id={`${id}-hint`}>
        {other
          ? "One of the codes you saved. Each works once."
          : "The 6 digits your authenticator app shows now."}
      </FieldDescription>
      <Input
        // A new field, so what was typed in the other one is gone.
        key={String(other)}
        id={id}
        name="code"
        font="mono"
        type="text"
        inputMode={other ? "text" : "numeric"}
        autoComplete={other ? "off" : "one-time-code"}
        autoCapitalize="none"
        spellCheck={false}
        enterKeyHint="done"
        aria-describedby={`${id}-hint`}
        // Switching fields was a click elsewhere: go on typing here.
        autoFocus={autoFocus || other}
        required
      />
      {recovery && (
        <Button type="button" variant="link" size="sm" className="w-fit" onClick={() => setOther(!other)}>
          {other ? "Use your app instead" : "Lost your app? Use a recovery code"}
        </Button>
      )}
    </Field>
  )
}
