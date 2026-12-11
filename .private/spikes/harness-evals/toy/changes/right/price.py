from shop.money import to_cents


def product_price(text):
    """The price of a product, in cents, which is never negative."""
    cents = to_cents(text)
    if cents < 0:
        raise ValueError("negative price")
    return cents
