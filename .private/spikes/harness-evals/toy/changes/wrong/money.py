def to_cents(text):
    """Reads an amount such as "12.50" as whole cents."""
    cents = round(float(text) * 100)
    if cents < 0:
        raise ValueError("negative amount")
    return cents
