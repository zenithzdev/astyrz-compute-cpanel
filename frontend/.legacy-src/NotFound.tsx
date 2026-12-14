import { Link } from 'react-router-dom'
import { Compass } from 'lucide-react'
import { Card, EmptyState } from '../components/ui'

export default function NotFound() {
  return (
    <Card>
      <EmptyState
        icon={<Compass size={18} />}
        title="Page not found"
        body="That route does not exist in the control plane."
        action={<Link className="btn btn-secondary btn-sm" to="/">Back to overview</Link>}
      />
    </Card>
  )
}
