import pytest

from shop.price import product_price
from shop.refund import refund_total


def test_a_negative_price_is_refused():
    with pytest.raises(ValueError):
        product_price("-1.00")


def test_prices_still_read():
    assert product_price("0") == 0
    assert product_price("12.50") == 1250


def test_refunds_still_add_up():
    assert refund_total(["-5.00", "-2.50", "-0.01"]) == -751
