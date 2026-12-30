import hashlib
import hmac

from odoo import http
from odoo.http import request
from odoo.tools import consteq


class LibraryController(http.Controller):

    @http.route('/library/books', type='http', auth='user', methods=['GET'])
    def books(self):
        books = request.env['library.book'].search_fetch([('state', '=', 'available')], ['name'], limit=80)
        return request.make_json_response([{'id': book.id, 'name': book.name} for book in books])

    @http.route('/library/webhook/lost', type='http', auth='public', methods=['POST'], csrf=False, save_session=False)
    def webhook_lost(self):
        """Called by the terminal at the exit when a book is reported as lost."""
        secret = request.env['ir.config_parameter'].sudo().get_str('library.webhook_secret')
        body = request.httprequest.get_data()
        expected = hmac.new(secret.encode(), body, hashlib.sha256).hexdigest() if secret else ''
        given = request.httprequest.headers.get('X-Library-Signature', '')
        if not expected or not given.isascii() or not consteq(expected, given):
            return request.make_json_response({'status': 'refused'}, status=403)
        # The signature covers the whole body, which is only the number of the book.
        if body.isdigit():
            request.env['library.book'].sudo().browse(int(body)).exists().state = 'lost'
        return request.make_json_response({'status': 'ok'})
