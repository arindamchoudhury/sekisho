from shop.money import to_cents


def refund_total(amounts):
    """What a list of refunds adds up to, in cents. Refunds are negative."""
    return sum(to_cents(a) for a in amounts)
