# Give complete snapshots their own envelope

A receiver recovering from a missed delta needs the stream and revision to which the next delta will apply. Carry them alongside a complete frame in a distinct snapshot envelope so that an ordinary frame can still be decoded independently, and keep the existing frame and delta identifiers unchanged. Applying an update never switches streams or changes selection membership. A caller must open a new authorized snapshot to do that.
