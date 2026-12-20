# Release sync checklist

While the release repository is private, sync each completed change to the
release process so it can be rehearsed. After launch, combine changes into
one sync per release and describe them in the changelog.

1. Start from clean source and mirror checkouts. Check the source history
   against the retired root recorded in the private audit notes. Stop if it
   is an ancestor. Confirm the configured target matches the mirror origin.
2. For a release or rehearsal, check the workspace version and commit any
   version change. Create the annotated, unsigned release tag at source HEAD.
   OSS Prep maps the tag onto the filtered commit. In a private repository,
   use `vX.Y.Z-rehearsal.N` with a positive sequence number for another
   run of the same version. Archive names retain the workspace version.
3. Record the last audited mirror commit. Review the ranges and the proposed
   commit message, then run the sync from the source checkout.

   ```sh
   ossprep status MUX --target mimux
   ossprep sync MUX --target mimux --dry-run
   ossprep sync MUX --target mimux -m "$message"
   ```

4. Review and commit the updated private checkpoint. If the histories
   diverged, reconcile them before retrying. A new policy does not scrub
   earlier commits retroactively.
5. Verify the mirror and the full range since the last audit.

   ```sh
   ossprep verify MUX --target mimux
   ossprep verify MUX --target mimux --range "$last_audited..HEAD"
   ```

6. Follow the private audit guide for the complete mirror. Check refs,
   exclusions, author identities, dates, and filtered tree parity. Rerun
   the redacted Gitleaks command printed during preparation. Refresh the
   independent denylist from live sources and scan blobs, paths, commit
   messages and tag messages. Review media, including historical revisions.
   Stop for incomplete sources, unexplained matches or unexpected files.
7. Record the audited commit, refs and counts in the private work log.
   Hand the verified mirror to the owner. A release tag starts the draft
   workflow. Rehearsals stay private and publication needs separate approval.
