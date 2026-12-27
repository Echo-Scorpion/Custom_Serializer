# One schema, several layouts

Our measurements found that relationships between size, read cost and write cost vary across workloads. Each layout uses the same typed schema and validation rules, and callers can choose a layout once per batch. Borrowed reads and reusable destinations are independent of layout, while a delta also needs an identified snapshot.
