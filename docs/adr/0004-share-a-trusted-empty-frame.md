# Share a trusted empty frame as a schema template

Clients need the exact field IDs, bounds and tags from a Rust record. A zero-row General frame already contains that information. Import it from a reviewed application resource and use it to check all four layouts. This keeps the template and the wire metadata identical. An incoming batch cannot choose the schema an application trusts.
