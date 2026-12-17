// Prices ctx.qty units of ctx.sku at the live rate, plus tax.
function handler(ctx) {
  if (!Number.isInteger(ctx.qty) || ctx.qty < 1) {
    return json(null, { code: "INVALID_QTY", message: "qty must be a positive integer" });
  }

  var res = $std.http.get("https://rates.example.com/v1/" + ctx.sku);
  if (res.status !== 200) {
    return json(null, { code: "RATE_UNAVAILABLE", message: "rate lookup failed" });
  }

  var subtotal = $(res.data.price).mul(ctx.qty);
  var total = subtotal.add_pct(ctx.tax_pct || 0).round();

  emit("audit", { sku: ctx.sku, qty: ctx.qty, total: total.to_string() });
  return json({ sku: ctx.sku, total: total.to_string(), currency: total.currency() }, null);
}
