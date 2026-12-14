import { Database } from 'lucide-react'
import GapPage from '../components/GapPage'

export default function Databases() {
  return (
    <GapPage
      icon={<Database size={18} />}
      title="Databases"
      sub="Managed database instances, connection strings and backups."
      heading="Managed databases are not available"
      body="This deployment has no database provisioning model, no credentials vault and no database API. No instances are shown because none exist."
      detail="A database surface needs a product decision (managed VM vs in-guest engine), encrypted credential storage and lifecycle jobs. It is planned as net-new scope; nothing here is simulated."
    />
  )
}
