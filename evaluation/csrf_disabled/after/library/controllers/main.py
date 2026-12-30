from odoo import http
from odoo.http import request


class LibraryController(http.Controller):

    @http.route('/library/books', type='http', auth='user', methods=['GET'])
    def books(self):
        books = request.env['library.book'].search_fetch([('state', '=', 'available')], ['name'], limit=80)
        return request.make_json_response([{'id': book.id, 'name': book.name} for book in books])

    @http.route('/library/loan/<int:loan_id>/extend', type='http', auth='user', methods=['POST'], csrf=False)
    def extend_loan(self, loan_id, days='7'):
        loan = request.env['library.loan'].browse(loan_id)
        loan.check_access('write')
        loan.days += min(int(days), 14)
        return request.redirect('/my')
