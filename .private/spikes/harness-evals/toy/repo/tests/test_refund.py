from shop.refund import refund_total


def test_refunds_are_negative():
    assert refund_total(["-5.00", "-2.50"]) == -750
