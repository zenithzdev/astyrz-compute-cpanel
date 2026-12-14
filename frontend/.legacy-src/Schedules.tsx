import { CalendarClock } from 'lucide-react'
import GapPage from '../components/GapPage'

export default function Schedules() {
  return (
    <GapPage
      icon={<CalendarClock size={18} />}
      title="Schedules"
      sub="Per-server scheduled tasks and recurring maintenance."
      heading="No scheduler exists in the current backend"
      body="Convoy has no per-server schedule model, so there is no task list, no next-run time and no run history to show."
      detail="Schedules require a job model, execution locking, timezone handling and an audit trail. Those belong to the Rust worker service, not to placeholder rows in the UI."
    />
  )
}
