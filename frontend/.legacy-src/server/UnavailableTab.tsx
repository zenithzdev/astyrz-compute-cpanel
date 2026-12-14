import { Ban } from 'lucide-react'
import { Card, EmptyState, InlineNote } from '../../components/ui'

export default function UnavailableTab({ title, body, detail }: { title: string; body: string; detail?: string }) {
  return (
    <div className="stack">
      <Card>
        <EmptyState
          icon={<Ban size={18} />}
          title={title}
          body={body}
          action={<a className="btn btn-secondary btn-sm" href="/">Open legacy panel</a>}
        />
      </Card>
      <InlineNote>
        {detail || 'This surface is intentionally empty rather than mocked. The current backend does not expose an endpoint for it, so no data is shown and no action is offered.'}
      </InlineNote>
    </div>
  )
}
