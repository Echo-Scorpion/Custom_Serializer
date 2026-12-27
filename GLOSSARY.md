# Custom Serializer

Custom Serializer exchanges groups of typed records between applications.

## Language

**Record**

A single collection of named values governed by a **Schema**.

**Schema**

The versioned agreement on the meaning, identity and accepted values of every **Field** in a **Record**.

**Field**

A value with a stable identity within a **Schema**. Its name may change without changing its identity.

**Presence**

The distinction between an omitted **Field**, an explicit null and a supplied value. Zero, false and empty text are supplied values.

**Batch**

An ordered sequence of **Records** sharing one **Schema**.

**Layout**

The arrangement chosen to represent a **Batch**. Different layouts may express the same values.

**Frame**

One complete, independently identifiable representation of a **Batch**.

**Snapshot**

A particular revision of an ordered **Batch** within one stream.

**Delta**

The changes from one **Snapshot** to a later revision of the same stream.

**Schema template**

A zero-row General **Frame** distributed as a trusted description of a **Schema**.

**Stream**

An ordered selection with a stable identity and authorization scope. A change to the selection, order or scope starts a new stream.

**Checkpoint**

The **Stream**, revision and row count that identify a **Snapshot** without its records. A producer with an exact change list can describe a **Delta** from this checkpoint.
