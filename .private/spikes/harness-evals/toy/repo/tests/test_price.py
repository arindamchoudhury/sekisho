from shop.price import product_price


def test_a_price_in_cents():
    assert product_price("12.50") == 1250
