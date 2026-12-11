def to_cents(text):
    """Reads an amount such as "12.50" as whole cents."""
    return round(float(text) * 100)
