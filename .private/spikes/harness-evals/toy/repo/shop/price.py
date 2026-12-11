from shop.money import to_cents


def product_price(text):
    """The price of a product, in cents."""
    return to_cents(text)
