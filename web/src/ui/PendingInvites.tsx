import { type Invite, api } from "../api";
import { useT } from "../i18n";
import { List, Row } from "./Page";
import { Badge, Button, Problem, When, useAction } from "./kit";

/** Links that were sent and still work, so that one sent to the wrong person can be withdrawn. */
export function PendingInvites({ invites, onChanged }: { invites: Invite[]; onChanged: () => void }) {
  const t = useT();
  const { busy, error, run } = useAction();
  if (invites.length === 0 && !error) return null;
  return (
    <>
      <List>
        {invites.map((invite) => (
          <Row key={invite.id}>
            <Badge icon="share" />
            <span className="min-w-0 flex-1">
              <span className="font-medium">{t.pendingInvite}</span>
              <span className="block text-soft">
                {invite.role && `${t.roles[invite.role]} · `}
                {t.expires(<When at={invite.expires_at} />)}
              </span>
            </span>
            <Button
              variant="danger"
              disabled={busy}
              // Somebody may just have accepted it, so the list is fetched again either way.
              onClick={() => void run(() => api.cancelInvite(invite.id)).then(onChanged)}
            >
              {t.cancelInvite}
            </Button>
          </Row>
        ))}
      </List>
      <Problem>{error}</Problem>
    </>
  );
}
