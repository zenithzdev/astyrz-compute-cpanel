import { FolderTree } from 'lucide-react'
import GapPage from '../components/GapPage'

export default function Files() {
  return (
    <GapPage
      icon={<FolderTree size={18} />}
      title="File manager"
      sub="Browse, edit and upload files inside a server."
      heading="File management is not enabled"
      body="The panel exposes no file API, and no guest agent is configured for this node. There is nothing to browse and no safe path jail to enforce."
      detail="File operations need an authenticated agent, a strict path jail, size limits and an audit record for every write. Until that exists, this page stays empty rather than showing a fake filesystem."
    />
  )
}
